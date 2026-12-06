//! Media representation manifest produced by the system `media.*` pipelines
//! (notepads/llm-media-pipeline-workflow-todo.md §3.1).
//!
//! The manifest is a pure, cacheable named object: it names content ids and
//! artifact object ids only. Credentials, expiry, run ids, workflow ids and
//! file names stay in the run output / delivery layer.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MEDIA_MANIFEST_SCHEMA_VERSION: u32 = 1;
pub const MEDIA_MANIFEST_OBJ_TYPE: &str = "mmanifest";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MediaEntryKind {
    Page,
    Frame,
    Audio,
    Image,
    /// A stretch of time of a recording or a video: `where.time_ms` to
    /// `where.end_ms`, `where.index` its number from 1; `text_obj_id` is what
    /// speech recognition heard in it, one `[mm:ss] text` line a phrase.
    Segment,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MediaEntryStatus {
    /// Representation produced.
    Ok,
    /// Page exists but carries no extractable text (scanned / blank page).
    NoText,
    /// The source has no such track (video without audio).
    Absent,
    /// Outside the requested range: present in the source, not processed.
    Unprocessed,
    /// Processing failed; `error` says why.
    Failed,
}

/// Which source the `page` / `time_ms` coordinates belong to.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MediaSourceRef {
    Original,
    Derived,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MediaWhere {
    pub source: MediaSourceRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_ms: Option<u64>,
    /// End of a segment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MediaEntry {
    pub kind: MediaEntryKind,
    #[serde(rename = "where")]
    pub location: MediaWhere,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_obj_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_obj_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_obj_id: Option<String>,
    /// Text recognized from the page image (`media.ocr_pages`); which of the
    /// two texts to read is the reader's choice, from `text_quality`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_text_obj_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_quality: Option<MediaTextQuality>,
    pub status: MediaEntryStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<MediaEntryError>,
}

/// Facts about the two texts of a page, in percent. `*_clean`: words made of
/// letters only (one leading / trailing punctuation allowed); `agreement`: OCR
/// words that also occur in the text layer.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MediaTextQuality {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_clean: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_clean: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agreement: Option<u8>,
    /// Mean word confidence tesseract reported, 0-100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_confidence: Option<u8>,
    /// Why the page has no OCR text: `skipped` (text layer kept), `empty`,
    /// `failed`, `lang_unavailable`, `tools_missing`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr: Option<String>,
}

/// What `media.ocr_pages` decided for the document (one page window).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MediaOcr {
    /// `ok` / `not_needed` / `lang_unavailable` / `tools_missing`.
    pub status: String,
    /// tesseract `-l` value, e.g. `chi_sim+eng`, `jpn_vert`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    /// Writing system: `Latin`, `Han`, `Japanese`, `Hangul`, `Cyrillic`, ...
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
    #[serde(default)]
    pub vertical: bool,
    /// Sampled pages showed the text layer disagrees with the page images.
    #[serde(default)]
    pub garbled_layer: bool,
    /// How the language was chosen.
    #[serde(default)]
    pub basis: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MediaEntryError {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub retryable: bool,
}

/// Pages or seconds: what the source has, what was asked for, what was done.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MediaRange {
    /// Total pages (documents) or duration in ms (video); `None` when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    /// Requested page numbers (1-based) or frame timestamps in ms.
    #[serde(default)]
    pub requested: Vec<u64>,
    /// Successfully processed page numbers / timestamps.
    #[serde(default)]
    pub processed: Vec<u64>,
    /// Requested but failed page numbers / timestamps.
    #[serde(default)]
    pub failed: Vec<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MediaManifest {
    pub schema_version: u32,
    /// `image` / `pdf` / `video` / `document`.
    pub family: String,
    /// Content id (chunk / chunklist) of the caller's original object.
    pub source_content_id: String,
    /// Content id of the derived source (document -> PDF); coordinates of
    /// `Derived` entries refer to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derived_content_id: Option<String>,
    #[serde(default)]
    pub probe: Value,
    pub range: MediaRange,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr: Option<MediaOcr>,
    pub entries: Vec<MediaEntry>,
    /// `true` when the whole source is covered: no entry is `Failed` or
    /// `Unprocessed` and every requested item has an `Ok` / `NoText` / `Absent`
    /// entry. A request for part of a source is therefore never complete.
    pub complete: bool,
}

impl MediaManifest {
    pub fn new(family: &str, source_content_id: &str) -> Self {
        Self {
            schema_version: MEDIA_MANIFEST_SCHEMA_VERSION,
            family: family.to_string(),
            source_content_id: source_content_id.to_string(),
            derived_content_id: None,
            probe: Value::Null,
            range: MediaRange::default(),
            ocr: None,
            entries: Vec::new(),
            complete: true,
        }
    }

    pub fn recompute_coverage(&mut self) {
        self.range.processed = self
            .entries
            .iter()
            .filter(|e| {
                matches!(
                    e.status,
                    MediaEntryStatus::Ok | MediaEntryStatus::NoText | MediaEntryStatus::Absent
                )
            })
            .filter_map(|e| entry_coordinate(e))
            .collect();
        self.range.failed = self
            .entries
            .iter()
            .filter(|e| e.status == MediaEntryStatus::Failed)
            .filter_map(|e| entry_coordinate(e))
            .collect();
        self.range.processed.sort_unstable();
        self.range.processed.dedup();
        self.range.failed.sort_unstable();
        self.range.failed.dedup();
        self.complete = self
            .entries
            .iter()
            .all(|e| !matches!(e.status, MediaEntryStatus::Failed | MediaEntryStatus::Unprocessed))
            && self
                .range
                .requested
                .iter()
                .all(|r| self.range.processed.contains(r));
    }

    /// Folds the manifest of another page range of the same source into this
    /// one: what `other` processed replaces the `Unprocessed` entry at the same
    /// coordinate.
    pub fn merge_range(&mut self, other: MediaManifest) {
        for entry in other.entries {
            if entry.status == MediaEntryStatus::Unprocessed {
                continue;
            }
            let coordinate = entry_coordinate(&entry);
            match self
                .entries
                .iter_mut()
                .find(|e| e.kind == entry.kind && entry_coordinate(e) == coordinate)
            {
                Some(slot) => *slot = entry,
                None => self.entries.push(entry),
            }
        }
        self.range.requested.extend(other.range.requested);
        self.range.requested.sort_unstable();
        self.range.requested.dedup();
        self.range.total = self.range.total.max(other.range.total);
        if self.ocr.as_ref().map_or(true, |o| o.lang.is_none()) && other.ocr.is_some() {
            self.ocr = other.ocr;
        }
        self.recompute_coverage();
    }

    /// `true` when any failed entry is retryable: the result is deliverable
    /// but must not be written to a reusable cache.
    pub fn has_retryable_failure(&self) -> bool {
        self.entries
            .iter()
            .any(|e| e.error.as_ref().map(|err| err.retryable).unwrap_or(false))
    }

    pub fn artifact_refs(&self) -> Vec<String> {
        let mut refs = Vec::new();
        for entry in &self.entries {
            for id in [&entry.text_obj_id, &entry.image_obj_id, &entry.audio_obj_id, &entry.ocr_text_obj_id]
                .into_iter()
                .flatten()
            {
                refs.push(id.clone());
            }
        }
        refs.sort();
        refs.dedup();
        refs
    }

    pub fn summary(&self) -> MediaManifestSummary {
        let mut summary = MediaManifestSummary {
            family: self.family.clone(),
            total: self.range.total,
            requested: self.range.requested.len() as u64,
            processed: self.range.processed.len() as u64,
            failed: self.range.failed.len() as u64,
            complete: self.complete,
            ..Default::default()
        };
        for entry in &self.entries {
            match entry.status {
                MediaEntryStatus::Ok => summary.ok += 1,
                MediaEntryStatus::NoText => summary.no_text += 1,
                MediaEntryStatus::Absent => summary.absent += 1,
                MediaEntryStatus::Unprocessed => summary.unprocessed += 1,
                MediaEntryStatus::Failed => {}
            }
            if entry.text_obj_id.is_some() {
                summary.text_entries += 1;
            }
            if entry.image_obj_id.is_some() {
                summary.image_entries += 1;
            }
            if entry.audio_obj_id.is_some() {
                summary.audio_entries += 1;
            }
            if entry.ocr_text_obj_id.is_some() {
                summary.ocr_entries += 1;
            }
        }
        summary
    }
}

fn entry_coordinate(entry: &MediaEntry) -> Option<u64> {
    entry
        .location
        .page
        .map(u64::from)
        .or(entry.location.time_ms)
        .or(entry.location.index.map(u64::from))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MediaManifestSummary {
    pub family: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    pub requested: u64,
    pub processed: u64,
    pub failed: u64,
    pub ok: u64,
    pub no_text: u64,
    pub absent: u64,
    pub unprocessed: u64,
    pub text_entries: u64,
    pub image_entries: u64,
    pub audio_entries: u64,
    #[serde(default)]
    pub ocr_entries: u64,
    pub complete: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(page: u32, status: MediaEntryStatus, retryable: bool) -> MediaEntry {
        MediaEntry {
            kind: MediaEntryKind::Page,
            location: MediaWhere { source: MediaSourceRef::Original, page: Some(page), time_ms: None, end_ms: None, index: None },
            text_obj_id: (status == MediaEntryStatus::Ok).then(|| format!("cyfile:{page}")),
            image_obj_id: None,
            audio_obj_id: None,
            ocr_text_obj_id: None,
            text_quality: None,
            status,
            error: (status == MediaEntryStatus::Failed).then(|| MediaEntryError {
                code: "tool_failed".into(),
                message: "render failed".into(),
                retryable,
            }),
        }
    }

    #[test]
    fn coverage_and_cacheability() {
        let mut manifest = MediaManifest::new("pdf", "sha256:abc");
        manifest.range.total = Some(3);
        manifest.range.requested = vec![1, 2, 3];
        manifest.entries = vec![
            page(1, MediaEntryStatus::Ok, false),
            page(2, MediaEntryStatus::NoText, false),
            page(3, MediaEntryStatus::Failed, true),
        ];
        manifest.recompute_coverage();
        assert_eq!(manifest.range.processed, vec![1, 2]);
        assert_eq!(manifest.range.failed, vec![3]);
        assert!(!manifest.complete);
        assert!(manifest.has_retryable_failure());
        assert_eq!(manifest.artifact_refs(), vec!["cyfile:1".to_string()]);
        let summary = manifest.summary();
        assert_eq!((summary.ok, summary.no_text, summary.failed), (1, 1, 1));

        manifest.entries[2] = page(3, MediaEntryStatus::NoText, false);
        manifest.recompute_coverage();
        assert!(manifest.complete);
        assert!(!manifest.has_retryable_failure());
        let json = serde_json::to_value(&manifest).unwrap();
        assert_eq!(json["entries"][0]["where"]["page"], 1);
        let back: MediaManifest = serde_json::from_value(json).unwrap();
        assert_eq!(back, manifest);
    }

    #[test]
    fn page_ranges_of_one_source_merge_into_one_catalog() {
        let window = |requested: Vec<u64>, statuses: [MediaEntryStatus; 4]| {
            let mut manifest = MediaManifest::new("pdf", "sha256:abc");
            manifest.range.total = Some(4);
            manifest.range.requested = requested;
            manifest.entries = statuses
                .iter()
                .enumerate()
                .map(|(i, status)| page(i as u32 + 1, *status, false))
                .collect();
            manifest.recompute_coverage();
            manifest
        };
        use MediaEntryStatus::{Ok, Unprocessed};
        let mut first = window(vec![1, 2], [Ok, Ok, Unprocessed, Unprocessed]);
        assert!(!first.complete);
        first.merge_range(window(vec![3, 4], [Unprocessed, Unprocessed, Ok, Ok]));
        assert_eq!(first.entries.len(), 4);
        assert!(first.entries.iter().all(|e| e.status == Ok));
        assert_eq!(first.range.requested, vec![1, 2, 3, 4]);
        assert_eq!(first.range.processed, vec![1, 2, 3, 4]);
        assert!(first.complete);
    }
}
