//! A folder the media workflow produced, unpacked as a local directory
//! (design/llm_context/LLM Understand Media.md §4.7,
//! notepads/llm-understand-media-upgrade-todo.md §3.3). The long-lived copy is
//! the workflow's step cache in the Named Store (or what an enterprise
//! definition keeps); this directory unpacks it where tools reach (`ls`,
//! `grep`, `cat`, cropping a page image) and can be deleted at any time: a path
//! into it names the source object, so the next call rebuilds it.
//!
//! A document (`pdf`, `document`):
//! ```text
//! <root>/<obj_id with ':' as '-'>/
//!   README.md       source, page count, where the text comes from, how to use
//!   index.tsv       page  status  text_source  chars  image_wh  first_line
//!   manifest.json   the merged MediaManifest and the manifest id of each window
//!   pages/0001.txt  the page's text as read (normalized; OCR where chosen)
//!   pages/0001.png  the page image
//!   .complete       what was written: manifest ids, text rule
//! ```
//! A video or a recording (`video`, `audio`; a recording has no frames):
//! ```text
//!   README.md
//!   index.tsv               segment  start  end  status  frames  speech
//!   transcript.txt          every segment's speech, one `[mm:ss-mm:ss] text` line a phrase
//!   segments/0001.txt       one segment's speech
//!   frames/0001-00m12s.jpg  a frame, numbered, at its time
//!   manifest.json  .complete
//! ```

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use buckyos_api::{MediaEntry, MediaEntryKind, MediaEntryStatus, MediaManifest};
use serde::{Deserialize, Serialize};

use super::pipeline::{
    format_clock, image_dimensions, page_file_name, progress, read_object_bytes, PageText, TextSource,
    TEXT_RULE_VERSION,
};

pub const CATALOG_DIR_ENV: &str = "LLM_UNDERSTAND_MEDIA_CATALOG_DIR";
pub const CATALOG_MAX_BYTES_ENV: &str = "LLM_UNDERSTAND_MEDIA_CATALOG_MAX_BYTES";
const DEFAULT_MAX_BYTES: u64 = 5 * 1024 * 1024 * 1024;
const IMAGE_READ_CONCURRENCY: usize = 8;
/// A half-written folder older than this is from a call that died.
const STALE_TMP: Duration = Duration::from_secs(3600);
const MANIFEST_FILE: &str = "manifest.json";
const COMPLETE_FILE: &str = ".complete";
pub const TRANSCRIPT_FILE: &str = "transcript.txt";

/// Where folders go: the Agent's tool cache, else the system temp directory.
pub fn catalog_root() -> PathBuf {
    std::env::var(CATALOG_DIR_ENV)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("llm_understand_media-catalog"))
}

pub fn dir_name(obj_id: &str) -> String {
    obj_id.replacen(':', "-", 1)
}

/// The object a folder is named after.
pub fn obj_id_of_dir(name: &str) -> Option<String> {
    let (kind, rest) = name.split_once('-')?;
    let id = format!("{kind}:{rest}");
    ndn_lib::ObjId::new(&id).ok().map(|_| id)
}

pub fn dir_of(root: &Path, obj_id: &str) -> PathBuf {
    root.join(dir_name(obj_id))
}

/// Where a folder came from.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct CatalogSource {
    pub obj_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub mime: String,
    /// The definition that made it.
    pub workflow: String,
    /// The path or URL the caller gave, when there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub given_as: Option<String>,
}

/// `manifest.json`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CatalogFile {
    pub source: CatalogSource,
    pub manifest_ids: Vec<String>,
    pub manifest: MediaManifest,
}

impl CatalogFile {
    /// A video or a recording: segments and frames rather than pages.
    pub fn is_timeline(&self) -> bool {
        is_timeline(&self.manifest)
    }
}

pub fn is_timeline(manifest: &MediaManifest) -> bool {
    matches!(manifest.family.as_str(), "video" | "audio")
}

/// The texts a folder holds: a document's pages, or the speech of each
/// segment of a timeline (by segment number).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FolderTexts {
    pub pages: BTreeMap<u64, PageText>,
    pub segments: BTreeMap<u32, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Complete {
    manifest_ids: Vec<String>,
    text_rule: u32,
    written_at: u64,
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn read_complete(dir: &Path) -> Option<Complete> {
    serde_json::from_str(&std::fs::read_to_string(dir.join(COMPLETE_FILE)).ok()?).ok()
}

/// When the folder in `dir` was written; `None` when it is not complete.
#[cfg(test)]
pub fn written_at(dir: &Path) -> Option<u64> {
    read_complete(dir).map(|c| c.written_at)
}

pub fn load(dir: &Path) -> Option<CatalogFile> {
    read_complete(dir)?;
    serde_json::from_str(&std::fs::read_to_string(dir.join(MANIFEST_FILE)).ok()?).ok()
}

/// The texts a folder holds, as written.
pub fn load_texts(dir: &Path, file: &CatalogFile) -> FolderTexts {
    let mut texts = FolderTexts::default();
    if file.is_timeline() {
        for entry in segment_entries(&file.manifest) {
            let Some(index) = entry.location.index else { continue };
            if let Ok(text) = std::fs::read_to_string(dir.join("segments").join(segment_file_name(index))) {
                texts.segments.insert(index, text);
            }
        }
        return texts;
    }
    let total = file.manifest.range.total.unwrap_or(0);
    let sources = index_sources(dir);
    for entry in &file.manifest.entries {
        let Some(page) = entry.location.page.map(u64::from) else { continue };
        let Some(source) = sources.get(&page).copied() else { continue };
        if let Ok(text) = std::fs::read_to_string(dir.join("pages").join(page_file_name(page, total, "txt"))) {
            texts.pages.insert(page, PageText { text, source });
        }
    }
    texts
}

fn index_sources(dir: &Path) -> BTreeMap<u64, TextSource> {
    let Ok(index) = std::fs::read_to_string(dir.join("index.tsv")) else {
        return BTreeMap::new();
    };
    index
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut cols = line.split('\t');
            let page = cols.next()?.parse().ok()?;
            let source = match cols.nth(1)? {
                "layer" => TextSource::Layer,
                "ocr" => TextSource::Ocr,
                _ => return None,
            };
            Some((page, source))
        })
        .collect()
}

pub fn segment_entries(manifest: &MediaManifest) -> Vec<&MediaEntry> {
    let mut entries: Vec<&MediaEntry> = manifest.entries.iter().filter(|e| e.kind == MediaEntryKind::Segment).collect();
    entries.sort_by_key(|e| (e.location.index, e.location.time_ms));
    entries
}

pub fn frame_entries(manifest: &MediaManifest) -> Vec<&MediaEntry> {
    let mut entries: Vec<&MediaEntry> = manifest.entries.iter().filter(|e| e.kind == MediaEntryKind::Frame).collect();
    entries.sort_by_key(|e| (e.location.time_ms, e.location.index));
    entries
}

pub fn segment_file_name(index: u32) -> String {
    format!("{index:04}.txt")
}

/// The number a frame goes by, in its file name too.
fn frame_number(entry: &MediaEntry, position: usize) -> usize {
    entry.location.index.map(|i| i as usize).unwrap_or(position + 1)
}

/// `0007-03m12s.jpg`, `0007-1h03m12s.jpg`: the frame's number and its time, to the second. The number tells two frames
/// of one second apart; the manifest has the exact time ([`frame_files`]).
pub fn frame_file_name(entry: &MediaEntry, position: usize, ext: &str) -> String {
    let index = frame_number(entry, position);
    let secs = entry.location.time_ms.unwrap_or(0) / 1000;
    let at = if secs >= 3600 {
        format!("{}h{:02}m{:02}s", secs / 3600, secs % 3600 / 60, secs % 60)
    } else {
        format!("{:02}m{:02}s", secs / 60, secs % 60)
    };
    format!("{index:04}-{at}.{ext}")
}

/// A path into a folder.
#[derive(Clone, Debug, PartialEq)]
pub enum CatalogTarget {
    Dir { dir: PathBuf, obj_id: String },
    /// A file in it (a page image, a frame, a segment's text).
    File { dir: PathBuf, obj_id: String, path: PathBuf },
}

impl CatalogTarget {
    pub fn dir(&self) -> &Path {
        match self {
            CatalogTarget::Dir { dir, .. } | CatalogTarget::File { dir, .. } => dir,
        }
    }

    pub fn obj_id(&self) -> &str {
        match self {
            CatalogTarget::Dir { obj_id, .. } | CatalogTarget::File { obj_id, .. } => obj_id,
        }
    }
}

/// Whether `path` is a folder or a file in one. A path that no longer exists
/// counts when it is under the folder root.
pub fn recognize(path: &Path, root: &Path) -> Option<CatalogTarget> {
    let path = if path.is_absolute() { path.to_path_buf() } else { std::env::current_dir().ok()?.join(path) };
    let is_catalog = |dir: &Path| dir.join(MANIFEST_FILE).is_file() || dir.parent().is_some_and(|p| p == root);
    let named = |dir: &Path| dir.file_name().and_then(|n| obj_id_of_dir(&n.to_string_lossy()));
    if !path.is_file() {
        if let Some(obj_id) = named(&path).filter(|_| is_catalog(&path)) {
            return Some(CatalogTarget::Dir { dir: path, obj_id });
        }
    }
    let mut dir = path.parent();
    for _ in 0..2 {
        let d = dir?;
        if let Some(obj_id) = named(d).filter(|_| is_catalog(d)) {
            return Some(CatalogTarget::File { dir: d.to_path_buf(), obj_id, path: path.clone() });
        }
        dir = d.parent();
    }
    None
}

/// One row of a document's `index.tsv`.
fn index_row(page: u64, status: &str, text: Option<&PageText>, image_wh: Option<(u32, u32)>) -> String {
    format!(
        "{page}\t{status}\t{}\t{}\t{}\t{}\n",
        text.map(|t| t.source.label()).unwrap_or("-"),
        text.map(|t| t.text.chars().count()).unwrap_or(0),
        image_wh.map(|(w, h)| format!("{w}x{h}")).unwrap_or_else(|| "-".to_string()),
        first_line(text.map(|t| t.text.as_str()).unwrap_or("")),
    )
}

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .replace('\t', " ")
        .chars()
        .take(80)
        .collect()
}

/// The words of a segment without the `[mm:ss-mm:ss]` marks.
fn speech_start(text: &str) -> String {
    let words: Vec<&str> = text
        .lines()
        .map(|l| l.trim())
        .map(|l| if l.starts_with('[') { l.split_once(']').map(|(_, r)| r.trim()).unwrap_or(l) } else { l })
        .filter(|l| !l.is_empty())
        .collect();
    first_line(&words.join(" "))
}

fn status_label(status: MediaEntryStatus) -> &'static str {
    match status {
        MediaEntryStatus::Ok => "ok",
        MediaEntryStatus::NoText => "no_text",
        MediaEntryStatus::Absent => "absent",
        MediaEntryStatus::Unprocessed => "unprocessed",
        MediaEntryStatus::Failed => "failed",
    }
}

fn readme_pages(dir: &Path, file: &CatalogFile, texts: &FolderTexts) -> String {
    let manifest = &file.manifest;
    let total = manifest.range.total.unwrap_or(manifest.entries.len() as u64);
    let layer = texts.pages.values().filter(|t| t.source == TextSource::Layer).count();
    let ocr = texts.pages.values().filter(|t| t.source == TextSource::Ocr).count();
    let none = total as usize - (layer + ocr).min(total as usize);
    let name = file.source.name.as_deref().unwrap_or("the document");
    let lang = manifest
        .ocr
        .as_ref()
        .and_then(|o| o.lang.as_deref())
        .map(|l| format!(" ({l})"))
        .unwrap_or_default();
    let unprocessed = manifest.entries.iter().filter(|e| e.status == MediaEntryStatus::Unprocessed).count();
    let failed = manifest.range.failed.len();
    let example = |ext| page_file_name(1, total, ext);
    let d = dir.display();
    format!(
        "# {name}, page by page\n\n\
         Source: {}object `{}` ({}){}.\n\
         Pages: {total}{}. Text from the PDF text layer on {layer} pages, from OCR{lang} on {ocr} pages, none on {none}.\n\n\
         This directory is a cache of the conversion, which the system keeps: it may be deleted at any time, and \
         `llm_understand_media` on any path in it rebuilds it without converting again.\n\n\
         ## Files\n\n\
         - `index.tsv`: one row a page: page, status, text_source (`layer` | `ocr` | `-`), chars, image_wh, first_line.\n\
         - `pages/{}`: the text of the page as the tool reads it (layout whitespace removed; OCR where the text layer is missing or does not match the page).\n\
         - `pages/{}`: the page image; cropping it shows what is there but adds no detail.\n\
         - `manifest.json`: the media manifest of the conversion.\n\n\
         ## Use\n\n\
         ```sh\n\
         grep -il <word> {d}/pages/*.txt                       # which pages mention it\n\
         llm_understand_media {d}/pages/{} --goal \"...\"   # look at one page image\n\
         llm_understand_media {d} --pages 14,50,70 --goal \"...\"  # several pages, text and image, in one call\n\
         llm_understand_media {d} --goal \"...\"                # the whole document\n\
         ```\n\n\
         To look at part of a page closely, crop the page image (ImageMagick `magick in.png -crop WxH+X+Y out.png`) \
         and pass the crop as an ordinary image.\n",
        file.source.given_as.as_deref().map(|g| format!("`{g}`, ")).unwrap_or_default(),
        file.source.obj_id,
        file.source.mime,
        if manifest.derived_content_id.is_some() { ", converted to PDF first; page numbers are the PDF's" } else { "" },
        if unprocessed + failed > 0 { format!(" ({unprocessed} not converted, {failed} failed)") } else { " (all converted)".to_string() },
        example("txt"),
        example("png"),
        example("png"),
    )
}

fn readme_timeline(dir: &Path, file: &CatalogFile, texts: &FolderTexts, frames: &[String]) -> String {
    let manifest = &file.manifest;
    let video = manifest.family == "video";
    let name = file.source.name.as_deref().unwrap_or(if video { "the video" } else { "the recording" });
    let duration = manifest.range.total.map(format_clock).unwrap_or_else(|| "?".to_string());
    let segments = segment_entries(manifest);
    let heard = texts.segments.values().filter(|t| !t.trim().is_empty()).count();
    let no_audio = segments.iter().all(|e| e.status == MediaEntryStatus::Absent);
    let d = dir.display();
    let speech = if no_audio {
        "It has no audio track.".to_string()
    } else {
        format!("Speech was heard in {heard} of {} segments (speech recognition: sounds other than speech are not in the text).", segments.len())
    };
    let mut out = format!(
        "# {name}, segment by segment\n\n\
         Source: {}object `{}` ({}).\n\
         Duration: {duration}, in {} segments{}. {speech}\n\n\
         This directory is a cache of the conversion, which the system keeps: it may be deleted at any time, and \
         `llm_understand_media` on any path in it rebuilds it without converting again.\n\n\
         ## Files\n\n\
         - `index.tsv`: one row a segment: segment, start, end, status, frames, speech (its first words).\n\
         - `{TRANSCRIPT_FILE}`: all the speech, one `[mm:ss-mm:ss] text` line a phrase.\n\
         - `segments/0001.txt`: the speech of one segment.\n",
        file.source.given_as.as_deref().map(|g| format!("`{g}`, ")).unwrap_or_default(),
        file.source.obj_id,
        file.source.mime,
        segments.len(),
        if video { format!(" and {} frames", frames.len()) } else { String::new() },
    );
    if video {
        out.push_str("- `frames/0001-00m12s.jpg`: a frame: its number and the time it shows.\n");
    }
    out.push_str("- `manifest.json`: the media manifest of the conversion.\n\n## Use\n\n```sh\n");
    out.push_str(&format!("grep -n <word> {d}/{TRANSCRIPT_FILE}                        # when it is said\n"));
    if let Some(frame) = frames.first() {
        out.push_str(&format!("llm_understand_media {d}/frames/{frame} --goal \"...\"   # look at one frame\n"));
    }
    out.push_str(&format!(
        "llm_understand_media {d} --time 04:00-06:00 --goal \"...\"  # one stretch, speech{} in one call\n",
        if video { " and frames" } else { "" }
    ));
    out.push_str(&format!("llm_understand_media {d} --goal \"...\"                   # the whole of it\n```\n"));
    out
}

/// Writes `pages/*.txt`, `index.tsv` and `README.md` of a document; images
/// come from `images` (page -> dimensions of the file written).
fn write_page_texts(dir: &Path, file: &CatalogFile, texts: &FolderTexts, images: &BTreeMap<u64, (u32, u32)>) -> Result<(), String> {
    let total = file.manifest.range.total.unwrap_or(0);
    let pages_dir = dir.join("pages");
    std::fs::create_dir_all(&pages_dir).map_err(|e| format!("create {}: {e}", pages_dir.display()))?;
    let mut index = String::from("page\tstatus\ttext_source\tchars\timage_wh\tfirst_line\n");
    for entry in &file.manifest.entries {
        let Some(page) = entry.location.page.map(u64::from) else { continue };
        let txt = pages_dir.join(page_file_name(page, total, "txt"));
        match texts.pages.get(&page) {
            Some(text) => std::fs::write(&txt, &text.text).map_err(|e| format!("write {}: {e}", txt.display()))?,
            None => {
                let _ = std::fs::remove_file(&txt);
            }
        }
        index.push_str(&index_row(page, status_label(entry.status), texts.pages.get(&page), images.get(&page).copied()));
    }
    std::fs::write(dir.join("index.tsv"), index).map_err(|e| format!("write index.tsv: {e}"))?;
    std::fs::write(dir.join("README.md"), readme_pages(dir, file, texts)).map_err(|e| format!("write README.md: {e}"))?;
    Ok(())
}

/// Writes `segments/*.txt`, `transcript.txt`, `index.tsv` and `README.md` of
/// a timeline; `frames`: the frame files written, by time.
fn write_timeline_texts(dir: &Path, file: &CatalogFile, texts: &FolderTexts, frames: &[(u64, String)]) -> Result<(), String> {
    let segments_dir = dir.join("segments");
    std::fs::create_dir_all(&segments_dir).map_err(|e| format!("create {}: {e}", segments_dir.display()))?;
    let mut index = String::from("segment\tstart\tend\tstatus\tframes\tspeech\n");
    let mut transcript = String::new();
    for entry in segment_entries(&file.manifest) {
        let Some(number) = entry.location.index else { continue };
        let start = entry.location.time_ms.unwrap_or(0);
        let end = entry.location.end_ms.unwrap_or(start);
        let text = texts.segments.get(&number).map(String::as_str).unwrap_or("");
        let txt = segments_dir.join(segment_file_name(number));
        if text.trim().is_empty() {
            let _ = std::fs::remove_file(&txt);
        } else {
            std::fs::write(&txt, text).map_err(|e| format!("write {}: {e}", txt.display()))?;
            transcript.push_str(text.trim_end());
            transcript.push('\n');
        }
        let shown: Vec<&str> = frames.iter().filter(|(t, _)| *t >= start && *t < end.max(start + 1)).map(|(_, f)| f.as_str()).collect();
        index.push_str(&format!(
            "{number}\t{}\t{}\t{}\t{}\t{}\n",
            format_clock(start),
            format_clock(end),
            status_label(entry.status),
            if shown.is_empty() { "-".to_string() } else { shown.join(",") },
            speech_start(text),
        ));
    }
    std::fs::write(dir.join(TRANSCRIPT_FILE), transcript).map_err(|e| format!("write {TRANSCRIPT_FILE}: {e}"))?;
    std::fs::write(dir.join("index.tsv"), index).map_err(|e| format!("write index.tsv: {e}"))?;
    let names: Vec<String> = frames.iter().map(|(_, f)| f.clone()).collect();
    std::fs::write(dir.join("README.md"), readme_timeline(dir, file, texts, &names)).map_err(|e| format!("write README.md: {e}"))?;
    Ok(())
}

fn readme(dir: &Path, file: &CatalogFile, texts: &FolderTexts) -> String {
    if file.is_timeline() {
        let names: Vec<String> = frame_files_on_disk(dir).into_iter().map(|(_, f)| f).collect();
        readme_timeline(dir, file, texts, &names)
    } else {
        readme_pages(dir, file, texts)
    }
}

fn png_dims_on_disk(path: &Path) -> Option<(u32, u32)> {
    use std::io::Read;
    let mut head = [0u8; 4096];
    let mut f = std::fs::File::open(path).ok()?;
    let n = f.read(&mut head).ok()?;
    image_dimensions(&head[..n])
}

/// Dimensions and size of an image file of a folder.
pub fn image_file_facts(path: &Path) -> Option<(u32, u32, u64)> {
    let (w, h) = png_dims_on_disk(path)?;
    Some((w, h, std::fs::metadata(path).ok()?.len()))
}

/// `(time_ms, file name)` of the frames on disk, by time.
pub fn frame_files_on_disk(dir: &Path) -> Vec<(u64, String)> {
    let Ok(entries) = std::fs::read_dir(dir.join("frames")) else { return Vec::new() };
    let mut frames: Vec<(u64, String)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            Some((time_of_frame_name(&name)?, name))
        })
        .collect();
    frames.sort();
    frames
}

pub struct FrameFile {
    pub time_ms: u64,
    pub name: String,
    pub obj_id: String,
}

/// The frames of a folder that are on disk, each with its object and its exact time.
pub fn frame_files(dir: &Path, manifest: &MediaManifest) -> Vec<FrameFile> {
    let names: BTreeMap<usize, String> = frame_files_on_disk(dir).into_iter().filter_map(|(_, name)| Some((name.split_once('-')?.0.parse().ok()?, name))).collect();
    frame_entries(manifest)
        .into_iter()
        .enumerate()
        .filter_map(|(i, e)| Some(FrameFile { time_ms: e.location.time_ms?, name: names.get(&frame_number(e, i))?.clone(), obj_id: e.image_obj_id.clone()? }))
        .collect()
}

fn time_of_frame_name(name: &str) -> Option<u64> {
    let stem = name.rsplit_once('.')?.0;
    let at = stem.split_once('-')?.1;
    let (h, rest) = match at.split_once('h') {
        Some((h, rest)) => (h.parse::<u64>().ok()?, rest),
        None => (0, at),
    };
    let (m, rest) = rest.split_once('m')?;
    let s = rest.strip_suffix('s')?;
    Some((h * 3600 + m.parse::<u64>().ok()? * 60 + s.parse::<u64>().ok()?) * 1000)
}

fn image_ext(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "png"
    } else if bytes.starts_with(b"RIFF") {
        "webp"
    } else {
        "jpg"
    }
}

/// Reads the images of `jobs` (file stem, object id) into `sub`; the file
/// names written, with their dimensions.
async fn write_images(dir: &Path, sub: &str, jobs: Vec<(String, String)>, fixed_ext: Option<&'static str>) -> Result<BTreeMap<String, (String, Option<(u32, u32)>)>, String> {
    let target = dir.join(sub);
    std::fs::create_dir_all(&target).map_err(|e| format!("create {}: {e}", target.display()))?;
    let mut written = BTreeMap::new();
    for batch in jobs.chunks(IMAGE_READ_CONCURRENCY) {
        let mut reads = tokio::task::JoinSet::new();
        for (stem, id) in batch.iter().cloned() {
            reads.spawn(async move { (stem, read_object_bytes(&id).await) });
        }
        while let Some(read) = reads.join_next().await {
            let (stem, bytes) = read.map_err(|e| format!("image read aborted: {e}"))?;
            let bytes = bytes.map_err(|e| format!("read the image {stem}: {e}"))?;
            let name = format!("{stem}.{}", fixed_ext.unwrap_or_else(|| image_ext(&bytes)));
            let path = target.join(&name);
            tokio::fs::write(&path, &bytes).await.map_err(|e| format!("write {}: {e}", path.display()))?;
            written.insert(stem, (name, image_dimensions(&bytes)));
        }
    }
    Ok(written)
}

async fn write_page_images(dir: &Path, manifest: &MediaManifest) -> Result<BTreeMap<u64, (u32, u32)>, String> {
    let total = manifest.range.total.unwrap_or(0);
    let jobs: Vec<(String, String)> = manifest
        .entries
        .iter()
        .filter_map(|e| {
            let page = u64::from(e.location.page?);
            let stem = page_file_name(page, total, "png").trim_end_matches(".png").to_string();
            Some((stem, e.image_obj_id.clone()?))
        })
        .collect();
    let written = write_images(dir, "pages", jobs, Some("png")).await?;
    Ok(written
        .into_iter()
        .filter_map(|(stem, (_, dims))| Some((stem.parse::<u64>().ok()?, dims?)))
        .collect())
}

async fn write_frames(dir: &Path, manifest: &MediaManifest) -> Result<Vec<(u64, String)>, String> {
    let entries = frame_entries(manifest);
    let jobs: Vec<(String, String)> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            let stem = frame_file_name(e, i, "x").trim_end_matches(".x").to_string();
            Some((stem, e.image_obj_id.clone()?))
        })
        .collect();
    if jobs.is_empty() {
        return Ok(Vec::new());
    }
    write_images(dir, "frames", jobs, None).await?;
    Ok(frame_files(dir, manifest).into_iter().map(|f| (f.time_ms, f.name)).collect())
}

fn write_complete(dir: &Path, manifest_ids: &[String]) -> Result<(), String> {
    let complete = Complete { manifest_ids: manifest_ids.to_vec(), text_rule: TEXT_RULE_VERSION, written_at: now_secs() };
    std::fs::write(dir.join(COMPLETE_FILE), serde_json::to_string(&complete).unwrap_or_default())
        .map_err(|e| format!("write {COMPLETE_FILE}: {e}"))
}

fn touch(path: &Path) {
    if let Ok(f) = std::fs::OpenOptions::new().append(true).open(path) {
        let _ = f.set_modified(SystemTime::now());
    }
}

/// Unpacks a folder into `<root>/<obj_id>`. The same conversion already there
/// is only touched; a newer text rule rewrites only a document's texts;
/// anything else is written beside it and renamed into place.
pub async fn write(root: &Path, file: &CatalogFile, texts: &FolderTexts) -> Result<PathBuf, String> {
    std::fs::create_dir_all(root).map_err(|e| format!("create {}: {e}", root.display()))?;
    let dir = dir_of(root, &file.source.obj_id);
    let total = file.manifest.range.total.unwrap_or(0);
    if let Some(done) = read_complete(&dir) {
        if done.manifest_ids == file.manifest_ids {
            if done.text_rule != TEXT_RULE_VERSION && !file.is_timeline() {
                let dims: BTreeMap<u64, (u32, u32)> = file
                    .manifest
                    .entries
                    .iter()
                    .filter_map(|e| {
                        let page = u64::from(e.location.page?);
                        Some((page, png_dims_on_disk(&dir.join("pages").join(page_file_name(page, total, "png")))?))
                    })
                    .collect();
                write_page_texts(&dir, file, texts, &dims)?;
                write_complete(&dir, &file.manifest_ids)?;
            } else {
                touch(&dir.join(COMPLETE_FILE));
            }
            return Ok(dir);
        }
    }
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    let tmp = root.join(format!(".tmp-{}-{}-{nanos}", dir_name(&file.source.obj_id), std::process::id()));
    let result = async {
        std::fs::create_dir_all(&tmp).map_err(|e| format!("create {}: {e}", tmp.display()))?;
        std::fs::write(tmp.join(MANIFEST_FILE), serde_json::to_vec_pretty(file).map_err(|e| e.to_string())?)
            .map_err(|e| format!("write {MANIFEST_FILE}: {e}"))?;
        if file.is_timeline() {
            let frames = write_frames(&tmp, &file.manifest).await?;
            write_timeline_texts(&tmp, file, texts, &frames)?;
        } else {
            let dims = write_page_images(&tmp, &file.manifest).await?;
            write_page_texts(&tmp, file, texts, &dims)?;
        }
        write_complete(&tmp, &file.manifest_ids)?;
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|e| format!("replace {}: {e}", dir.display()))?;
        }
        std::fs::rename(&tmp, &dir).map_err(|e| format!("move {} into place: {e}", tmp.display()))
    }
    .await;
    if let Err(err) = result {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(err);
    }
    // README and the usage lines name the final directory.
    let _ = std::fs::write(dir.join("README.md"), readme(&dir, file, texts));
    clean(root, &dir, max_bytes());
    Ok(dir)
}

fn max_bytes() -> u64 {
    std::env::var(CATALOG_MAX_BYTES_ENV)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(DEFAULT_MAX_BYTES)
}

fn dir_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_bytes(&e.path()),
            Ok(_) => e.metadata().map(|m| m.len()).unwrap_or(0),
            Err(_) => 0,
        })
        .sum()
}

/// Keeps the catalogs under `max` bytes by deleting the least recently used
/// (by `.complete` mtime), never `keep`; leftovers of dead calls go too.
pub fn clean(root: &Path, keep: &Path, max: u64) {
    let Ok(entries) = std::fs::read_dir(root) else { return };
    let mut catalogs: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if !path.is_dir() {
            continue;
        }
        if name.starts_with(".tmp-") {
            let old = entry.metadata().ok().and_then(|m| m.modified().ok()).and_then(|m| m.elapsed().ok());
            if old.is_some_and(|age| age > STALE_TMP) {
                let _ = std::fs::remove_dir_all(&path);
            }
            continue;
        }
        if obj_id_of_dir(&name).is_none() {
            continue;
        }
        let used = std::fs::metadata(path.join(COMPLETE_FILE)).and_then(|m| m.modified()).unwrap_or(UNIX_EPOCH);
        catalogs.push((used, dir_bytes(&path), path));
    }
    let mut total: u64 = catalogs.iter().map(|c| c.1).sum();
    catalogs.sort_by_key(|c| c.0);
    for (_, bytes, path) in catalogs {
        if total <= max {
            break;
        }
        if path == keep {
            continue;
        }
        if std::fs::remove_dir_all(&path).is_ok() {
            progress(format!("removed the folder {} (folders above {max} bytes)", path.display()));
            total = total.saturating_sub(bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use buckyos_api::{MediaEntry, MediaEntryKind, MediaSourceRef, MediaWhere};

    const OBJ: &str = "cyfile:25b7a541c0ffee25b7a541c0ffee25b7a541c0ffee25b7a541c0ffee0011";

    fn file(pages: u32) -> CatalogFile {
        let mut manifest = MediaManifest::new("pdf", "sha256:x");
        manifest.range.total = Some(u64::from(pages));
        manifest.range.requested = (1..=u64::from(pages)).collect();
        manifest.entries = (1..=pages)
            .map(|p| MediaEntry {
                kind: MediaEntryKind::Page,
                location: MediaWhere { source: MediaSourceRef::Original, page: Some(p), time_ms: None, end_ms: None, index: None },
                text_obj_id: Some(format!("cyfile:t{p}")),
                image_obj_id: None,
                audio_obj_id: None,
                ocr_text_obj_id: None,
                text_quality: None,
                status: MediaEntryStatus::Ok,
                error: None,
            })
            .collect();
        manifest.recompute_coverage();
        CatalogFile {
            source: CatalogSource { obj_id: OBJ.into(), name: Some("dk.pdf".into()), mime: "application/pdf".into(), workflow: "media.understand".into(), given_as: Some("/home/devtest/dk.pdf".into()) },
            manifest_ids: vec!["mmanifest:a".into()],
            manifest,
        }
    }

    fn texts(pages: u64) -> FolderTexts {
        FolderTexts {
            pages: (1..=pages).map(|p| (p, PageText { text: format!("page {p} the Colosseum\nmore"), source: if p == 2 { TextSource::Ocr } else { TextSource::Layer } })).collect(),
            segments: BTreeMap::new(),
        }
    }

    #[tokio::test]
    async fn a_catalog_is_written_reused_and_recognized() {
        let root = tempfile::tempdir().unwrap();
        let f = file(3);
        let dir = write(root.path(), &f, &texts(3)).await.unwrap();
        assert_eq!(dir, root.path().join(dir_name(OBJ)));
        assert_eq!(obj_id_of_dir(&dir_name(OBJ)).as_deref(), Some(OBJ));
        let index = std::fs::read_to_string(dir.join("index.tsv")).unwrap();
        assert!(index.starts_with("page\tstatus\ttext_source\tchars\timage_wh\tfirst_line\n"));
        assert!(index.contains("2\tok\tocr\t"), "{index}");
        assert!(std::fs::read_to_string(dir.join("pages/0002.txt")).unwrap().contains("Colosseum"));
        let readme = std::fs::read_to_string(dir.join("README.md")).unwrap();
        assert!(readme.contains("from OCR on 1 pages") && readme.contains(&format!("{}/pages/0001.png", dir.display())), "{readme}");
        let loaded = load(&dir).unwrap();
        assert_eq!(loaded, f);
        assert_eq!(load_texts(&dir, &loaded), texts(3));

        // Same conversion: kept. A new text rule would rewrite only texts; a new conversion replaces it.
        let before = written_at(&dir).unwrap();
        write(root.path(), &f, &texts(3)).await.unwrap();
        assert_eq!(written_at(&dir), Some(before));
        // An older text rule: only the texts are written again.
        let old = Complete { manifest_ids: f.manifest_ids.clone(), text_rule: TEXT_RULE_VERSION - 1, written_at: 1 };
        std::fs::write(dir.join(COMPLETE_FILE), serde_json::to_string(&old).unwrap()).unwrap();
        std::fs::write(dir.join("pages/0001.txt"), "stale").unwrap();
        write(root.path(), &f, &texts(3)).await.unwrap();
        assert!(std::fs::read_to_string(dir.join("pages/0001.txt")).unwrap().contains("Colosseum"));
        assert!(written_at(&dir).unwrap() > 1);
        let mut g = f.clone();
        g.manifest_ids = vec!["mmanifest:b".into()];
        write(root.path(), &g, &texts(2)).await.unwrap();
        assert_eq!(load(&dir).unwrap().manifest_ids, vec!["mmanifest:b".to_string()]);
        assert!(!dir.join("pages/0003.txt").exists());

        assert_eq!(recognize(&dir, root.path()), Some(CatalogTarget::Dir { dir: dir.clone(), obj_id: OBJ.into() }));
        let page = dir.join("pages/0101.png");
        assert_eq!(recognize(&page, root.path()), Some(CatalogTarget::File { dir: dir.clone(), obj_id: OBJ.into(), path: page.clone() }));
        assert_eq!(
            recognize(&dir.join("index.tsv"), root.path()).map(|t| t.dir().to_path_buf()),
            Some(dir.clone())
        );
        std::fs::remove_dir_all(&dir).unwrap();
        // Deleted: the path still names the object.
        assert_eq!(recognize(&page, root.path()).map(|t| t.obj_id().to_string()), Some(OBJ.to_string()));
        assert_eq!(recognize(&dir, root.path()).map(|t| t.obj_id().to_string()), Some(OBJ.to_string()));
        let elsewhere = tempfile::tempdir().unwrap();
        let lookalike = elsewhere.path().join(dir_name(OBJ)).join("pages/0001.png");
        assert_eq!(recognize(&lookalike, root.path()), None);
        assert_eq!(recognize(Path::new("/tmp/report.png"), root.path()), None);
    }

    fn timeline(family: &str) -> CatalogFile {
        let mut manifest = MediaManifest::new(family, "sha256:v");
        manifest.range.total = Some(150_000);
        for i in 0..3u32 {
            let start = u64::from(i) * 60_000;
            manifest.entries.push(MediaEntry {
                kind: MediaEntryKind::Segment,
                location: MediaWhere { source: MediaSourceRef::Original, page: None, time_ms: Some(start), end_ms: Some((start + 60_000).min(150_000)), index: Some(i + 1) },
                text_obj_id: (i != 1).then(|| format!("cyfile:s{i}")),
                image_obj_id: None,
                audio_obj_id: None,
                ocr_text_obj_id: None,
                text_quality: None,
                status: if i == 1 { MediaEntryStatus::NoText } else { MediaEntryStatus::Ok },
                error: None,
            });
        }
        CatalogFile {
            source: CatalogSource { obj_id: OBJ.into(), name: Some("talk.mp4".into()), mime: "video/mp4".into(), workflow: "media.understand".into(), given_as: None },
            manifest_ids: vec!["mmanifest:v".into()],
            manifest,
        }
    }

    #[tokio::test]
    async fn a_recording_folder_has_the_transcript_and_the_segments() {
        let root = tempfile::tempdir().unwrap();
        let f = timeline("audio");
        let texts = FolderTexts {
            pages: BTreeMap::new(),
            segments: BTreeMap::from([(1, "[00:01-00:04] hello there\n[00:05-00:09] second line\n".to_string()), (3, "[02:01-02:05] the end\n".to_string())]),
        };
        let dir = write(root.path(), &f, &texts).await.unwrap();
        let transcript = std::fs::read_to_string(dir.join(TRANSCRIPT_FILE)).unwrap();
        assert_eq!(transcript, "[00:01-00:04] hello there\n[00:05-00:09] second line\n[02:01-02:05] the end\n");
        assert!(dir.join("segments/0001.txt").is_file() && !dir.join("segments/0002.txt").exists());
        let index = std::fs::read_to_string(dir.join("index.tsv")).unwrap();
        assert!(index.contains("1\t00:00\t01:00\tok\t-\thello there second line\n"), "{index}");
        assert!(index.contains("2\t01:00\t02:00\tno_text\t-\t\n"), "{index}");
        let readme = std::fs::read_to_string(dir.join("README.md")).unwrap();
        assert!(readme.contains("Speech was heard in 2 of 3 segments") && readme.contains("--time 04:00-06:00"), "{readme}");
        assert!(!readme.contains("frames/"), "{readme}");
        assert_eq!(load_texts(&dir, &load(&dir).unwrap()), texts);
    }

    #[test]
    fn frame_names_carry_the_number_and_the_time() {
        let f = timeline("video");
        let mut e = f.manifest.entries[0].clone();
        e.kind = MediaEntryKind::Frame;
        e.location.index = Some(7);
        e.location.time_ms = Some(192_500);
        assert_eq!(frame_file_name(&e, 0, "jpg"), "0007-03m12s.jpg");
        e.location.time_ms = Some(3_792_000);
        assert_eq!(frame_file_name(&e, 0, "jpg"), "0007-1h03m12s.jpg");
        assert_eq!(time_of_frame_name("0007-1h03m12s.jpg"), Some(3_792_000));
        assert_eq!(time_of_frame_name("0007-03m12s.jpg"), Some(192_000));
        assert_eq!(speech_start("[00:01-00:02] a\n[00:03-00:04] b"), "a b");
    }

    #[test]
    fn two_frames_of_one_second_keep_their_own_object_and_time() {
        let mut f = timeline("video");
        let base = f.manifest.entries[0].clone();
        let frame = |index: Option<u32>, at: u64, id: &str| MediaEntry {
            kind: MediaEntryKind::Frame,
            location: MediaWhere { source: MediaSourceRef::Original, page: None, time_ms: Some(at), end_ms: None, index },
            image_obj_id: Some(id.into()),
            ..base.clone()
        };
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("frames")).unwrap();
        for numbered in [true, false] {
            let frames = [frame(numbered.then_some(1), 8_100, "cyfile:a"), frame(numbered.then_some(2), 8_600, "cyfile:b")];
            f.manifest.entries = frames.to_vec();
            for (i, e) in frames.iter().enumerate() {
                std::fs::write(dir.path().join("frames").join(frame_file_name(e, i, "jpg")), b"x").unwrap();
            }
            let on_disk: Vec<(u64, String, String)> = frame_files(dir.path(), &f.manifest).into_iter().map(|f| (f.time_ms, f.name, f.obj_id)).collect();
            assert_eq!(on_disk, vec![(8_100, "0001-00m08s.jpg".into(), "cyfile:a".into()), (8_600, "0002-00m08s.jpg".into(), "cyfile:b".into())]);
        }
    }

    #[tokio::test]
    async fn the_least_recently_used_catalogs_go_above_the_limit() {
        let root = tempfile::tempdir().unwrap();
        let mut dirs = Vec::new();
        for i in 0..3 {
            let mut f = file(2);
            f.source.obj_id = format!("cyfile:{i:064x}");
            dirs.push(write(root.path(), &f, &texts(2)).await.unwrap());
            std::thread::sleep(Duration::from_millis(20));
        }
        touch(&dirs[0].join(COMPLETE_FILE));
        let stale = root.path().join(".tmp-x-1-2");
        std::fs::create_dir_all(&stale).unwrap();
        let one = dir_bytes(&dirs[0]);
        clean(root.path(), &dirs[2], one * 2);
        assert!(dirs[0].exists(), "used last");
        assert!(!dirs[1].exists(), "least recently used");
        assert!(dirs[2].exists(), "just written");
        assert!(stale.exists(), "a fresh temp dir may belong to a call at work");
    }
}
