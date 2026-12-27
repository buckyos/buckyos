//! `media.montage` (notepads/smart-video-editing-todo.md D1, D2): cuts a film from stretches of several originals by an
//! edit list — stretches and photos, motion and joins, captions, original sound, music and voice.
//!
//! The edit list is data: ids, whole milliseconds, a few enums and numbers. It names no path, address, command or
//! filter; caption text stays in a subtitle file. The film is cut in two passes, a shot at a time
//! and then the whole. The second reads the pieces one after another: opened side by side, every shot holds a decoder
//! and its pictures (forty shots: 8 GiB).
//!
//! Time: `[in_ms, out_ms)` of the original, counted from its start. A shot starts where the one before it ends, less
//! any overlap. Film times become frames once, from the film's start, so nothing drifts.

use super::video::{input_args, photo_input_args, MAX_PHOTO_PIXELS};
use super::{function_revised, resource_limit, tool_output_error, tools, MONTAGE, STDOUT_LIMIT};
use crate::native::{
    invalid_params, ExecutionLane, NativeContext, NativeFunction, NativeOutcome, ToolEnvironment, ToolInput, ToolOutput,
};
use async_trait::async_trait;
use buckyos_api::{error_codes, FunctionObject, ThunkExecutionError};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const MAX_SOURCES: usize = 200;
pub const MAX_SHOTS: usize = 400;
pub const MAX_TRACKS: usize = 32;
const MAX_CAPTIONS: usize = 16;
const MAX_CAPTION_CHARS: usize = 120;
/// A film's length at most.
pub const MAX_FILM_MS: u64 = 2 * 3600 * 1000;
const RATE: u32 = 48_000;
/// An original may end this much before its container says; the last picture is held that long.
const END_SLACK_MS: u64 = 250;
/// Sound cut in the middle of a wave clicks: that much of it is faded at a hard cut.
const DECLICK_MS: f64 = 8.0;
/// How much lower a shot's own sound lies when it is kept `under` music or voice.
const UNDER_DB: f64 = -14.0;
/// Seconds a track takes to step back before a quiet place, and to return after it.
const QUIET_IN: f64 = 0.4;
const QUIET_OUT: f64 = 0.8;

/// The trigger also resolved its object id, size and name; only the content is read.
#[derive(Debug, Clone, Deserialize)]
pub struct Source {
    pub id: String,
    pub content_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JoinKind {
    Cut,
    Dissolve,
    WipeLeft,
    WipeRight,
    SlideLeft,
    SlideRight,
    FadeBlack,
    FadeWhite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Join {
    #[serde(rename = "type")]
    pub kind: JoinKind,
    pub ms: u64,
}

impl Join {
    fn transition(&self) -> Option<&'static str> {
        match self.kind {
            JoinKind::Dissolve => Some("fade"),
            JoinKind::WipeLeft => Some("wipeleft"),
            JoinKind::WipeRight => Some("wiperight"),
            JoinKind::SlideLeft => Some("slideleft"),
            JoinKind::SlideRight => Some("slideright"),
            _ => None,
        }
    }

    fn overlap(&self) -> u64 {
        if self.transition().is_some() { self.ms } else { 0 }
    }

    /// What the join uses up of the shot before it (`Out`) or after it.
    fn takes(&self, opening: bool) -> u64 {
        match self.kind {
            JoinKind::Cut => 0,
            _ if opening || self.transition().is_some() => self.ms,
            _ => self.ms.div_ceil(2),
        }
    }

    fn colour(&self) -> Option<&'static str> {
        match self.kind {
            JoinKind::FadeBlack => Some("black"),
            JoinKind::FadeWhite => Some("white"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SoundMode {
    Keep,
    Under,
    Mute,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Sound {
    pub mode: SoundMode,
    #[serde(default)]
    pub gain_db: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    Contain,
    Cover,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Motion {
    ZoomIn,
    ZoomOut,
    PanLeft,
    PanRight,
    PanUp,
    PanDown,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Caption {
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shot {
    pub id: String,
    pub source: String,
    pub in_ms: u64,
    pub out_ms: u64,
    pub join: Join,
    pub sound: Sound,
    pub fit: Fit,
    #[serde(default)]
    pub photo: bool,
    pub motion: Option<Motion>,
    #[serde(default)]
    pub captions: Vec<Caption>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    Music,
    Voice,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Track {
    pub id: String,
    pub kind: TrackKind,
    pub source: String,
    pub in_ms: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub gain_db: f64,
    pub fade_in_ms: u64,
    pub fade_out_ms: u64,
    /// Where it steps back for what is heard in the shots, in the film's time.
    #[serde(default)]
    pub quiet: Vec<Quiet>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Quiet {
    pub start_ms: u64,
    pub end_ms: u64,
    pub gain_db: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Output {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub fade_out_ms: u64,
}

impl Output {
    fn frame(&self, ms: u64) -> u64 {
        (ms * u64::from(self.fps) + 500) / 1000
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditList {
    pub sources: Vec<Source>,
    pub shots: Vec<Shot>,
    #[serde(default)]
    pub tracks: Vec<Track>,
    pub output: Output,
    #[serde(default)]
    pub name: String,
}

/// A shot on the film's own time line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    pub start_ms: u64,
    pub end_ms: u64,
    /// The film's frames it covers, `[from, to)`.
    pub from: u64,
    pub to: u64,
}

/// An id of the edit list. It comes back in the result, whose object ids the caller is then allowed to read
/// (`get_run_output`): nothing that looks like an object id may pass through.
fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn refuse(message: impl Into<String>, details: Value) -> ThunkExecutionError {
    invalid_params(message).with_details(details)
}

impl EditList {
    pub fn parse(params: &Value) -> Result<Self, ThunkExecutionError> {
        let list: EditList = serde_json::from_value(params.clone()).map_err(|err| invalid_params(format!("edit list: {err}")))?;
        list.check()?;
        Ok(list)
    }

    /// Everything that can be judged without opening an original.
    fn check(&self) -> Result<(), ThunkExecutionError> {
        if self.shots.is_empty() {
            return Err(invalid_params("the edit list has no shots"));
        }
        for (what, have, most) in [("sources", self.sources.len(), MAX_SOURCES), ("shots", self.shots.len(), MAX_SHOTS), ("tracks", self.tracks.len(), MAX_TRACKS)] {
            if have > most {
                return Err(resource_limit(format!("{have} {what}, at most {most}"), json!({ what: have, "max": most })));
            }
        }
        let mut sources = BTreeMap::new();
        for source in &self.sources {
            if !plain_id(&source.id) || sources.insert(source.id.as_str(), source).is_some() {
                return Err(refuse("source ids are unique letters, digits, `-` and `_`", json!({"source": source.id.len()})));
            }
        }
        let known = |id: &str| sources.contains_key(id);
        let o = self.output;
        if o.width % 2 != 0 || o.height % 2 != 0 || !(64..=3840).contains(&o.width) || !(64..=3840).contains(&o.height) || !(10..=60).contains(&o.fps) {
            return Err(refuse("the picture is even, 64…3840 on a side, at 10…60 frames a second", json!({"output": o})));
        }
        let mut names = std::collections::BTreeSet::new();
        let mut photos = BTreeMap::new();
        for (i, shot) in self.shots.iter().enumerate() {
            if !plain_id(&shot.id) || !names.insert(shot.id.as_str()) {
                return Err(refuse("shot ids are unique letters, digits, `-` and `_`", json!({"index": i})));
            }
            let at = |message: String| refuse(format!("shot `{}`: {message}", shot.id), json!({"shot": shot.id, "in_ms": shot.in_ms, "out_ms": shot.out_ms}));
            if !known(&shot.source) {
                return Err(at("its source is not in the edit list".into()));
            }
            if photos.insert(&shot.source, shot.photo).is_some_and(|photo| photo != shot.photo) {
                return Err(at("one source cannot be both a photo and a video".into()));
            }
            if shot.out_ms <= shot.in_ms {
                return Err(at("it ends where it starts, or before".into()));
            }
            if (shot.join.kind == JoinKind::Cut) != (shot.join.ms == 0) {
                return Err(at("a cut has no length, every other join has one".into()));
            }
            if shot.join.ms > 10_000 {
                return Err(at("a join lasts at most 10000 ms".into()));
            }
            if i == 0 && shot.join.transition().is_some() {
                return Err(at("the first shot has nothing to dissolve from, wipe or slide over".into()));
            }
            if shot.photo && (shot.in_ms != 0 || shot.sound.mode != SoundMode::Mute) {
                return Err(at("a photo starts at zero and is silent".into()));
            }
            let length = shot.out_ms - shot.in_ms;
            if length > MAX_FILM_MS {
                return Err(at(format!("a shot lasts at most {MAX_FILM_MS} ms")));
            }
            if shot.captions.len() > MAX_CAPTIONS {
                return Err(at(format!("at most {MAX_CAPTIONS} captions per shot")));
            }
            for caption in &shot.captions {
                if caption.end_ms <= caption.start_ms || caption.end_ms > length {
                    return Err(at("caption times must lie inside the shot".into()));
                }
                if caption.text.trim().is_empty() || caption.text.chars().count() > MAX_CAPTION_CHARS
                    || caption.text.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
                {
                    return Err(at(format!("a caption is one line of 1 to {MAX_CAPTION_CHARS} characters")));
                }
            }
            let after = self.shots.get(i + 1).map_or(0, |next| next.join.takes(false));
            let taken = shot.join.takes(i == 0).saturating_add(after);
            if taken > length {
                return Err(at(format!("its joins take {taken} ms of its {length}")));
            }
            if !shot.sound.gain_db.is_finite() || shot.sound.gain_db.abs() > 40.0 {
                return Err(at("its gain is within ±40 dB".into()));
            }
        }
        let placed = self.placed();
        let film = placed.last().map_or(0, |p| p.end_ms);
        if film > MAX_FILM_MS {
            return Err(resource_limit(format!("the film is {film} ms long, at most {MAX_FILM_MS}"), json!({"duration_ms": film, "max_ms": MAX_FILM_MS})));
        }
        if o.fade_out_ms > film {
            return Err(invalid_params("the film is shorter than its closing fade"));
        }
        let mut last_end = 0;
        for (start, end, shot, _) in self.cues(&placed) {
            if start < last_end {
                return Err(refuse("captions overlap in the film", json!({"shot": shot})));
            }
            if o.frame(start) == o.frame(end) {
                return Err(refuse("a caption must cover at least one output frame", json!({"shot": shot, "fps": o.fps})));
            }
            last_end = end;
        }
        for track in &self.tracks {
            let at = |message: &str| refuse(format!("track `{}`: {message}", track.id), json!({"track": track.id}));
            if !plain_id(&track.id) || !names.insert(track.id.as_str()) {
                return Err(refuse("track ids are unique letters, digits, `-` and `_`", json!({})));
            }
            if !known(&track.source) {
                return Err(at("its source is not in the edit list"));
            }
            if track.end_ms <= track.start_ms || track.end_ms > film {
                return Err(at("it plays inside the film"));
            }
            if track.fade_in_ms + track.fade_out_ms > track.end_ms - track.start_ms {
                return Err(at("its fades are longer than it plays"));
            }
            if !track.gain_db.is_finite() || track.gain_db.abs() > 40.0 {
                return Err(at("its gain is within ±40 dB"));
            }
            if track.quiet.iter().any(|q| q.start_ms < track.start_ms || q.end_ms > track.end_ms || q.end_ms <= q.start_ms || !(-60.0..=0.0).contains(&q.gain_db)) {
                return Err(at("its quiet places lie in it and lower it by up to 60 dB"));
            }
        }
        Ok(())
    }

    fn cues(&self, placed: &[Placed]) -> Vec<(u64, u64, &str, &str)> {
        let mut cues = Vec::new();
        for (shot, p) in self.shots.iter().zip(placed) {
            for caption in &shot.captions {
                cues.push((p.start_ms + caption.start_ms, p.start_ms + caption.end_ms, shot.id.as_str(), caption.text.as_str()));
            }
        }
        cues.sort_unstable();
        cues
    }

    pub fn placed(&self) -> Vec<Placed> {
        let mut out: Vec<Placed> = Vec::with_capacity(self.shots.len());
        let mut end = 0u64;
        for (i, shot) in self.shots.iter().enumerate() {
            let start = if i == 0 { 0 } else { end.saturating_sub(shot.join.overlap()) };
            end = start + (shot.out_ms - shot.in_ms);
            let from = self.output.frame(start);
            out.push(Placed { start_ms: start, end_ms: end, from, to: self.output.frame(end).max(from + 1) });
        }
        out
    }
}

/// What ffprobe says of an input, as far as cutting it needs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub duration_ms: u64,
    /// As shown: turned the way the phone was held, square pixels.
    pub width: u32,
    pub height: u32,
    pub anamorphic: bool,
    pub video: bool,
    pub audio: bool,
    /// HLG or PQ: shown on an ordinary screen only after tone mapping.
    pub hdr: bool,
    pub fps: f64,
    pub rotation: i64,
    pub video_codec: String,
    pub audio_codec: String,
    pub video_frames: u64,
}

fn ratio(text: &str) -> Option<f64> {
    let (a, b) = text.split_once(['/', ':'])?;
    let (a, b) = (a.parse::<f64>().ok()?, b.parse::<f64>().ok()?);
    (b != 0.0 && a != 0.0).then_some(a / b)
}

pub fn parse_facts(text: &str) -> Result<Facts, ThunkExecutionError> {
    let value: Value = serde_json::from_str(text)
        .map_err(|err| ThunkExecutionError::new(error_codes::TOOL_FAILED, format!("ffprobe output is not JSON: {err}")).with_details(json!({"tool": "ffprobe"})))?;
    let seconds = |v: Option<&Value>| v.and_then(Value::as_str).and_then(|s| s.parse::<f64>().ok()).filter(|s| *s > 0.0);
    let mut facts = Facts::default();
    let mut duration = seconds(value.pointer("/format/duration"));
    for stream in value.get("streams").and_then(Value::as_array).into_iter().flatten() {
        let text = |key: &str| stream.get(key).and_then(Value::as_str).unwrap_or("");
        match text("codec_type") {
            "video" if !facts.video && stream.pointer("/disposition/attached_pic").and_then(Value::as_u64) != Some(1) => {
                facts.video = true;
                facts.video_codec = text("codec_name").to_string();
                let dim = |key: &str| stream.get(key).and_then(Value::as_u64).unwrap_or(0) as f64;
                let sar = ratio(text("sample_aspect_ratio")).unwrap_or(1.0);
                facts.anamorphic = (sar - 1.0).abs() > 0.001;
                let (mut w, mut h) = (dim("width") * sar, dim("height"));
                facts.rotation = stream
                    .get("side_data_list")
                    .or_else(|| value.pointer("/frames/0/side_data_list"))
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .find_map(|d| d.get("rotation").and_then(Value::as_f64))
                    .unwrap_or(0.0)
                    .round() as i64;
                if facts.rotation.rem_euclid(180) == 90 {
                    std::mem::swap(&mut w, &mut h);
                }
                (facts.width, facts.height) = (w.round() as u32, h.round() as u32);
                facts.hdr = matches!(text("color_transfer"), "arib-std-b67" | "smpte2084");
                facts.fps = ratio(text("avg_frame_rate")).or_else(|| ratio(text("r_frame_rate"))).unwrap_or(0.0);
                facts.video_frames = text("nb_read_packets").parse().unwrap_or(0);
                // the container is as long as its longest track; a shot needs pictures
                duration = seconds(stream.get("duration")).or(duration);
            }
            "audio" if !facts.audio => {
                facts.audio = true;
                facts.audio_codec = text("codec_name").to_string();
                if !facts.video && duration.is_none() {
                    duration = seconds(stream.get("duration"));
                }
            }
            _ => {}
        }
    }
    facts.duration_ms = (duration.unwrap_or(0.0) * 1000.0).round() as u64;
    Ok(facts)
}

pub async fn facts_of(ctx: &NativeContext, input: &ToolInput, count: bool) -> Result<Facts, ThunkExecutionError> {
    let mut args = strings(["-show_streams", "-show_format"]);
    if count {
        args.push("-count_packets".into());
    }
    args.extend(input_args(input));
    probe_facts(ctx, args, false).await
}

pub async fn photo_facts_of(ctx: &NativeContext, input: &ToolInput) -> Result<Facts, ThunkExecutionError> {
    let mut args = strings(["-read_intervals", "%+#1", "-show_entries", "stream=codec_type,codec_name,width,height,sample_aspect_ratio:frame_side_data=rotation"]);
    args.extend(photo_input_args(input));
    let facts = probe_facts(ctx, args, true).await?;
    if !facts.video || facts.width == 0 || facts.height == 0 || !matches!(facts.video_codec.as_str(), "mjpeg" | "png" | "webp") {
        return Err(invalid_params("a photo must be a JPEG, PNG or WebP image"));
    }
    Ok(facts)
}

async fn probe_facts(ctx: &NativeContext, input: Vec<String>, photo: bool) -> Result<Facts, ThunkExecutionError> {
    let ffprobe = ctx.tool_path(tools::FFPROBE)?;
    let mut args = strings(["-v", "error", "-print_format", "json"]);
    args.extend(input);
    let out = ctx.run_tool(&ffprobe, &args, STDOUT_LIMIT).await?;
    if photo && out.stderr_tail.contains("max pixel count") {
        return Err(resource_limit(format!("a photo may have at most {MAX_PHOTO_PIXELS} pixels"), json!({"max_pixels": MAX_PHOTO_PIXELS})));
    }
    if !out.success {
        return Err(tool_output_error(&out, "probe failed"));
    }
    parse_facts(&out.stdout_string())
}

pub fn function_object() -> FunctionObject {
    let id = json!({"type": "string", "minLength": 1, "maxLength": 64, "pattern": "^[A-Za-z0-9_-]+$"});
    let ms = json!({"type": "integer", "minimum": 0});
    function_revised(
        MONTAGE,
        "impl-4",
        true,
        &[],
        json!({
            "type": "object",
            "required": ["sources", "shots", "output"],
            "additionalProperties": false,
            "properties": {
                "sources": {"type": "array", "items": {"type": "object", "required": ["id", "content_id"], "additionalProperties": false, "properties": {
                    "id": id, "content_id": {"type": "string"}, "obj_id": {"type": "string"}, "size": {"type": "integer"}, "name": {"type": "string"}
                }}},
                "shots": {"type": "array", "items": {"type": "object", "additionalProperties": false,
                    "required": ["id", "source", "in_ms", "out_ms", "join", "sound", "fit"], "properties": {
                    "id": id, "source": id, "in_ms": ms, "out_ms": ms, "join": {"type": "object"}, "sound": {"type": "object"},
                    "fit": {"type": "string", "enum": ["contain", "cover"]},
                    "photo": {"type": "boolean"},
                    "motion": {"type": "string", "enum": ["zoom_in", "zoom_out", "pan_left", "pan_right", "pan_up", "pan_down"]},
                    "captions": {"type": "array", "maxItems": MAX_CAPTIONS, "items": {"type": "object", "additionalProperties": false,
                        "required": ["text", "start_ms", "end_ms"], "properties": {
                            "text": {"type": "string", "minLength": 1, "maxLength": MAX_CAPTION_CHARS}, "start_ms": ms, "end_ms": ms
                        }
                    }}
                }}},
                "tracks": {"type": "array", "items": {"type": "object"}},
                "output": {"type": "object"},
                "name": {"type": "string", "maxLength": 200}
            }
        }),
        "media.montage",
        json!({
            "type": "object",
            "required": ["film_obj_id", "bytes", "duration_ms", "width", "height", "fps", "shots", "tracks", "warnings"],
            "additionalProperties": false,
            "properties": {
                "film_obj_id": {"type": "string"},
                "bytes": {"type": "integer"},
                "duration_ms": {"type": "integer"},
                "width": {"type": "integer"},
                "height": {"type": "integer"},
                "fps": {"type": "integer"},
                "frames": {"type": "integer"},
                "video_codec": {"type": "string"},
                "audio_codec": {"type": "string"},
                "shots": {"type": "array", "items": {"type": "object"}},
                "tracks": {"type": "array", "items": {"type": "object"}},
                "warnings": {"type": "array", "items": {"type": "object"}},
                "temp_bytes": {"type": "integer"}
            }
        }),
    )
}

pub struct Montage;

impl Montage {
    pub const TOOLS: &'static [&'static str] = &[tools::FFPROBE, tools::FFMPEG];
}

/// `-<option>` with a filter too long for a command line: from a file, in the words of this ffmpeg (7 has `-/option`,
/// older ones a `_script` option that 8 dropped).
pub(crate) async fn graph_file(ctx: &NativeContext, option: &str, name: &str, graph: &str) -> Result<[String; 2], ThunkExecutionError> {
    let path = ctx.temp_dir.join(name);
    tokio::fs::write(&path, graph).await.map_err(|err| crate::native::internal_error(format!("write the filter graph: {err}")))?;
    let version = ctx.env.tool(tools::FFMPEG).map(|t| t.version.as_str()).unwrap_or("");
    let major = version.trim_start_matches(['n', 'N', 'v']).split(|c: char| !c.is_ascii_digit()).next().and_then(|v| v.parse::<u32>().ok());
    let flag = match major {
        Some(old) if old < 7 => match option.split_once(':') {
            Some((filter, stream)) => format!("-{filter}_script:{stream}"),
            None => format!("-{option}_script"),
        },
        _ => format!("-/{option}"),
    };
    Ok([flag, path.to_string_lossy().into_owned()])
}

fn seconds(ms: f64) -> String {
    format!("{:.4}", ms / 1000.0)
}

fn strings<const N: usize>(args: [&str; N]) -> Vec<String> {
    args.map(String::from).to_vec()
}

/// What this ffmpeg can do, asked before the first original is opened.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Abilities {
    pub tone_map: bool,
}

async fn abilities(ctx: &NativeContext, ffmpeg: &Path, list: &EditList) -> Result<Abilities, ThunkExecutionError> {
    let ask = |what: &str| {
        let args = strings(["-hide_banner", what]);
        async move { ctx.run_tool(ffmpeg, &args, STDOUT_LIMIT).await?.ok().map(|out| out.stdout_string()) }
    };
    let has = |list: &str, name: &str| list.lines().any(|line| line.split_whitespace().nth(1) == Some(name));
    let encoders = ask("-encoders").await?;
    let filters = ask("-filters").await?;
    let mut missing: Vec<&str> = ["libx264", "aac"].into_iter().filter(|name| !has(&encoders, name)).collect();
    missing.extend(["xfade", "tpad", "amix", "sidechaincompress", "alimiter"].into_iter().filter(|name| !has(&filters, name)));
    if list.shots.iter().any(|s| s.motion.is_some()) && !has(&filters, "zoompan") {
        missing.push("zoompan");
    }
    if list.shots.iter().any(|s| !s.captions.is_empty()) && !has(&filters, "ass") {
        missing.push("ass");
    }
    if !missing.is_empty() {
        return Err(ThunkExecutionError::new(error_codes::TOOLS_MISSING, format!("the ffmpeg of this node cannot cut a film: it lacks {}", missing.join(", ")))
            .with_details(json!({"tools_missing": missing, "tool": "ffmpeg"})));
    }
    Ok(Abilities { tone_map: has(&filters, "zscale") && has(&filters, "tonemap") })
}

fn movement(motion: Motion, frames: u64, width: u32, height: u32, fps: u32) -> String {
    let progress = format!("(1-cos(PI*on/{}))/2", frames.saturating_sub(1).max(1));
    let (zoom, x, y) = match motion {
        Motion::ZoomIn => (format!("1+0.12*{progress}"), "0.5".into(), "0.5".into()),
        Motion::ZoomOut => (format!("1.12-0.12*{progress}"), "0.5".into(), "0.5".into()),
        Motion::PanLeft => ("1.12".into(), format!("1-{progress}"), "0.5".into()),
        Motion::PanRight => ("1.12".into(), progress, "0.5".into()),
        Motion::PanUp => ("1.12".into(), "0.5".into(), format!("1-{progress}")),
        Motion::PanDown => ("1.12".into(), "0.5".into(), progress),
    };
    format!("zoompan=z='{zoom}':x='(iw-iw/zoom)*({x})':y='(ih-ih/zoom)*({y})':d=1:s={width}x{height}:fps={fps}")
}

/// The picture of one shot, in the film's size, rate and colours, exactly `frames` long.
pub fn picture_filter(list: &EditList, index: usize, placed: &Placed, facts: &Facts, tone_map: bool) -> String {
    let (shot, o) = (&list.shots[index], list.output);
    let fps = f64::from(o.fps);
    let mut chain = vec![format!("fps={}:start_time=0", o.fps)];
    if shot.photo {
        chain.push("trim=end_frame=1".into());
    }
    if facts.anamorphic {
        chain.push("scale=trunc(iw*sar/2)*2:ih,setsar=1".into());
    }
    let factor = if shot.motion.is_some() && o.width.max(o.height) <= 1920 { 2 } else { 1 };
    let (w, h) = (o.width * factor, o.height * factor);
    chain.push(match shot.fit {
        Fit::Contain => format!("scale={w}:{h}:force_original_aspect_ratio=decrease:force_divisible_by=2:flags=lanczos"),
        Fit::Cover => format!("scale={w}:{h}:force_original_aspect_ratio=increase:force_divisible_by=2:flags=lanczos,crop={w}:{h}"),
    });
    if facts.hdr && tone_map {
        chain.push("zscale=t=linear:npl=203,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=mobius:desat=0,zscale=t=bt709:m=bt709:r=tv".into());
    } else {
        chain.push("scale=out_color_matrix=bt709:out_range=tv".into());
    }
    let frames = placed.to - placed.from;
    let length = frames as f64 / fps * 1000.0;
    // the last picture stands in for the frames an original lacks at its end; `-frames:v` ends the shot
    let format = if shot.motion.is_some() { "yuv444p" } else { "yuv420p" };
    chain.push(format!("setsar=1,format={format},tpad=stop_mode=clone:stop_duration={}", seconds(length + 1000.0)));
    if let Some(motion) = shot.motion {
        let (mut width, mut height) = (o.width, o.height);
        if shot.fit == Fit::Contain && facts.width > 0 && facts.height > 0 {
            let scale = (f64::from(width) / f64::from(facts.width)).min(f64::from(height) / f64::from(facts.height));
            let even = |size: u32| ((f64::from(size) * scale / 2.0).round() as u32).max(1) * 2;
            (width, height) = (even(facts.width), even(facts.height));
        }
        chain.push(movement(motion, frames, width, height, o.fps));
    }
    if shot.fit == Fit::Contain {
        chain.push(format!("pad={}:{}:(ow-iw)/2:(oh-ih)/2:black", o.width, o.height));
    }
    if let Some(colour) = shot.join.colour() {
        chain.push(format!("fade=t=in:st=0:d={}:color={colour}", seconds(shot.join.takes(index == 0) as f64)));
    }
    if let Some((colour, takes)) = list.shots.get(index + 1).and_then(|next| next.join.colour().map(|c| (c, next.join.takes(false) as f64))) {
        chain.push(format!("fade=t=out:st={}:d={}:color={colour}", seconds(length - takes), seconds(takes)));
    }
    if index + 1 == list.shots.len() && o.fade_out_ms > 0 {
        let takes = (o.fade_out_ms as f64).min(length);
        chain.push(format!("fade=t=out:st={}:d={}:color=black", seconds(length - takes), seconds(takes)));
    }
    chain.join(",")
}

/// How many frames each shot shares with the one before it.
pub fn shared_frames(list: &EditList, placed: &[Placed]) -> Vec<u64> {
    let shared = |i: usize| if i > 0 && list.shots[i].join.overlap() > 0 { placed[i - 1].to.saturating_sub(placed[i].from) } else { 0 };
    (0..list.shots.len()).map(shared).collect()
}

/// Cuts `[0:v:0]`, put into the film's form by `filter`, at two of its frames.
fn picture_piece(filter: &str, from: u64, to: u64) -> Vec<String> {
    let mut args = strings(["-filter_complex"]);
    args.push(format!("[0:v:0]{filter},trim=start_frame={from}:end_frame={to},setpts=PTS-STARTPTS[p]"));
    args.extend(["-map".into(), "[p]".into(), "-frames:v".into(), (to - from).to_string()]);
    args
}

/// A picture file between the passes: what it loses is not seen in the film.
fn working_picture(path: &Path) -> Vec<String> {
    let mut args = strings(["-c:v", "libx264", "-preset", "veryfast", "-crf", "14", "-pix_fmt", "yuv420p", "-map_metadata", "-1", "-threads"]);
    args.extend([encoder_threads(), path.to_string_lossy().into_owned()]);
    args
}

/// As many as x264 takes by itself, but no more than 16: each holds pictures, and beyond that they gain little.
fn encoder_threads() -> String {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    (cores * 3 / 2).clamp(1, 16).to_string()
}

/// Pictures counted, not timed: a container rounds times to the millisecond.
fn counted(fps: u32) -> String {
    format!("settb=1/{fps},setpts=N,fps={fps},setsar=1")
}

fn caption_text(text: &str, columns: usize) -> String {
    let mut lines = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut remaining = chars.as_slice();
    while remaining.len() > columns {
        let split = remaining[..columns].iter().rposition(|c| c.is_whitespace()).filter(|i| *i >= columns / 2).map_or(columns, |i| i + 1);
        lines.push(remaining[..split].iter().collect::<String>());
        remaining = &remaining[split..];
    }
    lines.push(remaining.iter().collect());
    lines.iter()
        .map(|line| line.trim().replace('\\', "\\\u{2060}").replace('{', "\\{").replace('}', "\\}"))
        .collect::<Vec<_>>()
        .join("\\N")
}

async fn caption_filter(ctx: &NativeContext, list: &EditList, placed: &[Placed]) -> Result<String, ThunkExecutionError> {
    let cues = list.cues(placed);
    if cues.is_empty() {
        return Ok(String::new());
    }
    let Output { width, height, fps, .. } = list.output;
    let size = f64::from(width.min(height)) / 15.0;
    let columns = (f64::from(width) * 0.88 / size) as usize;
    let margin = height * 7 / 100;
    let outline = size / 20.0;
    let mut ass = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: {width}\nPlayResY: {height}\nScaledBorderAndShadow: yes\n\n\
         [V4+ Styles]\n\
         Format: Name,Fontname,Fontsize,PrimaryColour,SecondaryColour,OutlineColour,BackColour,Bold,Italic,Underline,StrikeOut,ScaleX,ScaleY,Spacing,Angle,BorderStyle,Outline,Shadow,Alignment,MarginL,MarginR,MarginV,Encoding\n\
         Style: Default,Noto Sans CJK SC,{size:.2},&H00FFFFFF,&H00FFFFFF,&H00000000,&H66000000,0,0,0,0,100,100,0,0,1,{outline:.2},0,2,0,0,{margin},1\n\n\
         [Events]\nFormat: Layer,Start,End,Style,Name,MarginL,MarginR,MarginV,Effect,Text\n"
    );
    let time = |ms: u64| {
        let cs = list.output.frame(ms) * 100 / u64::from(fps);
        format!("{}:{:02}:{:02}.{:02}", cs / 360000, cs / 6000 % 60, cs / 100 % 60, cs % 100)
    };
    for (start, end, _, text) in cues {
        ass.push_str(&format!("Dialogue: 0,{},{},Default,,0,0,0,,{}\n", time(start), time(end), caption_text(text, columns)));
    }
    let path = ctx.temp_dir.join("captions.ass");
    tokio::fs::write(&path, ass).await.map_err(|err| crate::native::internal_error(format!("write the captions: {err}")))?;
    let file = path.to_string_lossy().replace('\\', "\\\\").replace('\'', "\\'").replace(':', "\\:");
    Ok(format!(",ass=filename='{}'", file.replace('\'', "'\\''")))
}

/// One sound laid into the film: its file, where it starts, and how it comes and goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Laid {
    pub at_ms: f64,
    pub length_ms: f64,
    pub gain_db: f64,
    pub fade_in_ms: f64,
    pub fade_out_ms: f64,
    /// `(from, to, dB)` in its own time.
    pub quiet: Vec<(f64, f64, f64)>,
}

/// Which sound each shot gives and how it is faded: over an overlap the two cross, at a fade it goes with the picture,
/// at a hard cut only the click is taken off, and where the original simply runs on nothing is touched.
pub fn shot_sounds(list: &EditList, placed: &[Placed]) -> Vec<Option<Laid>> {
    let fps = f64::from(list.output.fps);
    let edge = |before: Option<&Shot>, after: Option<&Shot>, opening: bool| -> f64 {
        let Some(after) = after else { return DECLICK_MS };
        if after.join.kind != JoinKind::Cut {
            return after.join.takes(opening) as f64;
        }
        match before {
            Some(before) if before.source == after.source && before.out_ms == after.in_ms => 0.0,
            _ => DECLICK_MS,
        }
    };
    list.shots
        .iter()
        .enumerate()
        .map(|(i, shot)| {
            let gain = match shot.sound.mode {
                SoundMode::Mute => return None,
                SoundMode::Keep => shot.sound.gain_db,
                SoundMode::Under => shot.sound.gain_db + UNDER_DB,
            };
            let length_ms = (placed[i].to - placed[i].from) as f64 / fps * 1000.0;
            let mut fade_out_ms = edge(Some(shot), list.shots.get(i + 1), false);
            if i + 1 == list.shots.len() && list.output.fade_out_ms > 0 {
                fade_out_ms = (list.output.fade_out_ms as f64).min(length_ms);
            }
            Some(Laid {
                at_ms: placed[i].from as f64 / fps * 1000.0,
                length_ms,
                gain_db: gain,
                fade_in_ms: edge(i.checked_sub(1).map(|p| &list.shots[p]), Some(shot), i == 0).min(length_ms / 2.0),
                fade_out_ms: fade_out_ms.min(length_ms),
                quiet: Vec::new(),
            })
        })
        .collect()
}

/// Sound made exactly `length` seconds long.
fn exactly(length: &str) -> String {
    format!("apad=whole_dur={length},atrim=0:{length}")
}

fn sound_chain(input: usize, sound: &Laid, label: &str) -> String {
    let mut chain = vec![format!("[{input}:a:0]aresample={RATE}:async=1:first_pts=0,aformat=sample_fmts=fltp:channel_layouts=stereo,atrim=0:{}", seconds(sound.length_ms))];
    if sound.gain_db != 0.0 {
        chain.push(format!("volume={:.2}dB", sound.gain_db));
    }
    if !sound.quiet.is_empty() {
        // On its way down before the place begins and back up after it, the lowest where two meet. The gain is worked
        // out once for each frame: frames of 5 ms make no steps one could hear.
        let place = |&(from, to, db): &(f64, f64, f64)| {
            format!("{db:.2}*clip((t-{})/{QUIET_IN}+1,0,1)*clip(({}-t)/{QUIET_OUT}+1,0,1)", seconds(from), seconds(to))
        };
        let lowest = sound.quiet.iter().map(place).reduce(|all, one| format!("min({all},{one})")).unwrap_or_default();
        chain.push(format!("asetnsamples=n=240:p=0,volume='pow(10,({lowest})/20)':eval=frame"));
    }
    if sound.fade_in_ms > 0.0 {
        chain.push(format!("afade=t=in:st=0:d={}:curve=qsin", seconds(sound.fade_in_ms)));
    }
    if sound.fade_out_ms > 0.0 {
        chain.push(format!("afade=t=out:st={}:d={}:curve=qsin", seconds((sound.length_ms - sound.fade_out_ms).max(0.0)), seconds(sound.fade_out_ms)));
    }
    let samples = (sound.at_ms / 1000.0 * f64::from(RATE)).round() as u64;
    chain.push(format!("adelay={samples}S:all=1[{label}]"));
    chain.join(",")
}

/// The film's sound from the shots' own (`shots`), the music and the voice, each `(input number, how it is laid)`.
/// Voice pushes both others down while it speaks.
pub fn sound_graph(shots: &[(usize, Laid)], music: &[(usize, Laid)], voice: &[(usize, Laid)], film_ms: f64) -> (String, String) {
    let mut graph = Vec::new();
    let length = seconds(film_ms);
    let bus = |graph: &mut Vec<String>, name: &str, sounds: &[(usize, Laid)]| {
        let mut labels = String::new();
        for (n, (input, sound)) in sounds.iter().enumerate() {
            let label = format!("{name}{n}");
            graph.push(sound_chain(*input, sound, &label));
            labels.push_str(&format!("[{label}]"));
        }
        // Silence underneath keeps every bus as long as the film, also the empty one. Its length is given, and that of
        // every pad: an endless source cut by `atrim` now and then makes ffmpeg 7.1 spin for good.
        graph.push(format!("anullsrc=r={RATE}:cl=stereo:d={length}[{name}z]"));
        graph.push(format!("{labels}[{name}z]amix=inputs={}:duration=longest:normalize=0,{}[{name}]", sounds.len() + 1, exactly(&length)));
    };
    bus(&mut graph, "own", shots);
    bus(&mut graph, "music", music);
    let under = if voice.is_empty() {
        ["own", "music"].map(String::from)
    } else {
        bus(&mut graph, "voice", voice);
        graph.push("[voice]asplit=3[says][key0][key1]".into());
        ["own", "music"].into_iter().enumerate().map(|(i, name)| {
            graph.push(format!("[{name}][key{i}]sidechaincompress=threshold=0.02:ratio=8:attack=60:release=600[{name}low]"));
            format!("{name}low")
        }).collect::<Vec<_>>().try_into().expect("two buses")
    };
    let says = if voice.is_empty() { "" } else { "[says]" };
    graph.push(format!(
        "[{}][{}]{says}amix=inputs={}:duration=longest:normalize=0,alimiter=limit=0.95:level=false,atrim=0:{length}[sound]",
        under[0],
        under[1],
        if voice.is_empty() { 2 } else { 3 }
    ));
    (graph.join(";"), "sound".into())
}

struct Opened {
    input: ToolInput,
    facts: Facts,
}

struct Pass<'a> {
    ctx: &'a NativeContext,
    ffmpeg: PathBuf,
    /// Written so far in the temp directory.
    temp_bytes: u64,
}

impl Pass<'_> {
    async fn run(&self, args: Vec<String>, what: &str) -> Result<ToolOutput, ThunkExecutionError> {
        let out = self.ctx.run_tool(&self.ffmpeg, &args, 64 * 1024).await?;
        if out.success {
            return Ok(out);
        }
        if out.stderr_tail.contains("No space left on device") {
            return Err(resource_limit(format!("{what}: no space left for the working files"), json!({"tool": out.tool, "reason": "disk_full"})));
        }
        Err(tool_output_error(&out, what))
    }

    async fn wrote(&mut self, path: &Path) -> Result<u64, ThunkExecutionError> {
        let size = tokio::fs::metadata(path).await.map(|m| m.len()).unwrap_or(0);
        self.temp_bytes += size;
        let most = self.ctx.limits.max_temp_bytes;
        if self.temp_bytes > most {
            return Err(resource_limit(format!("the working files of the film passed {most} bytes"), json!({"temp_bytes": self.temp_bytes, "max_temp_bytes": most})));
        }
        Ok(size)
    }
}

#[async_trait]
impl NativeFunction for Montage {
    fn tools(&self) -> &'static [&'static str] {
        Self::TOOLS
    }

    fn lane(&self) -> ExecutionLane {
        ExecutionLane::Video
    }

    fn fingerprint(&self, env: &ToolEnvironment) -> BTreeMap<String, String> {
        let mut fingerprint = env.fingerprint_for(Self::TOOLS);
        tools::insert_font_fingerprint(env, &mut fingerprint);
        fingerprint
    }

    async fn invoke(&self, ctx: &NativeContext, params: &Value) -> Result<NativeOutcome, ThunkExecutionError> {
        let list = EditList::parse(params)?;
        let placed = list.placed();
        let film = *placed.last().expect("checked: there are shots");
        let fps = f64::from(list.output.fps);
        let film_ms = film.to as f64 / fps * 1000.0;
        ctx.require_tools(Self::TOOLS)?;
        let ffmpeg = ctx.tool_path(tools::FFMPEG)?;
        let can = abilities(ctx, &ffmpeg, &list).await?;
        let mut pass = Pass { ctx, ffmpeg, temp_bytes: 0 };
        let mut warnings: Vec<Value> = Vec::new();

        // every original is opened, by its own address, and judged before anything is encoded
        let mut opened: BTreeMap<&str, Opened> = BTreeMap::new();
        for source in &list.sources {
            let input = ctx.open_tool_input(&source.content_id, &format!("source-{}", source.id)).await?;
            let photo = list.shots.iter().any(|s| s.source == source.id && s.photo);
            let facts = if photo { photo_facts_of(ctx, &input).await } else { facts_of(ctx, &input, false).await };
            let facts = facts.map_err(|err| {
                let details = json!({"source": source.id, "cause": err.details});
                ThunkExecutionError::new(err.code, format!("source `{}` cannot be read as media: {}", source.id, err.message)).with_details(details)
            })?;
            opened.insert(source.id.as_str(), Opened { input, facts });
        }
        for shot in &list.shots {
            let facts = &opened[shot.source.as_str()].facts;
            let at = json!({"shot": shot.id, "source": shot.source, "length_ms": facts.duration_ms, "out_ms": shot.out_ms});
            if !facts.video {
                return Err(refuse(format!("shot `{}`: its original has no picture", shot.id), at));
            }
            if facts.duration_ms > 0 && shot.out_ms > facts.duration_ms + END_SLACK_MS {
                return Err(refuse(format!("shot `{}` ends at {} ms, its original at {}", shot.id, shot.out_ms, facts.duration_ms), at));
            }
            if facts.hdr && !can.tone_map && !warnings.iter().any(|w| w["code"] == "hdr_not_converted") {
                warnings.push(json!({"code": "hdr_not_converted", "source": shot.source}));
            }
        }
        for track in &list.tracks {
            if !opened[track.source.as_str()].facts.audio {
                return Err(refuse(format!("track `{}`: its file has no sound", track.id), json!({"track": track.id})));
            }
        }

        // first pass: each shot in the film's form, picture and sound apart
        let sounds = shot_sounds(&list, &placed);
        let mut own: Vec<(usize, Laid)> = Vec::new();
        let shared = shared_frames(&list, &placed);
        let mut strung: Vec<String> = Vec::new();
        let mut sound_files: Vec<(PathBuf, Laid)> = Vec::new();
        for (i, shot) in list.shots.iter().enumerate() {
            ctx.check_cancelled()?;
            let Opened { input, facts } = &opened[shot.source.as_str()];
            let frames = placed[i].to - placed[i].from;
            let length_ms = frames as f64 / fps * 1000.0;
            // what it shares with its neighbours is cut apart, for the joins; each by a command of its own: written by
            // one, the pictures of the first wait in memory for the second to begin (a minute of 1080p: 6 GiB)
            let (head, tail) = (shared[i], frames - shared.get(i + 1).copied().unwrap_or(0));
            let file = |part: &str| ctx.temp_dir.join(format!("{part}-{i}.mkv"));
            let mut pieces = vec![(file("head"), 0, head), (file("shot"), head, tail), (file("tail"), tail, frames)];
            pieces.retain(|(_, from, to)| to > from);
            let sound = sounds[i].clone().filter(|_| facts.audio).map(|laid| (ctx.temp_dir.join(format!("shot-{i}.wav")), laid));
            let filter = picture_filter(&list, i, &placed[i], facts, can.tone_map);
            for (n, (path, from, to)) in pieces.iter().enumerate() {
                let mut args = strings(["-v", "error", "-nostdin", "-y"]);
                if shot.photo {
                    args.extend(["-framerate".into(), list.output.fps.to_string()]);
                    args.extend(photo_input_args(input));
                } else {
                    args.extend(["-ss".into(), seconds(shot.in_ms as f64), "-t".into(), seconds(length_ms + 500.0)]);
                    args.extend(input_args(input));
                }
                args.extend(picture_piece(&filter, *from, *to));
                args.extend(working_picture(path));
                if let Some((path, _)) = sound.as_ref().filter(|_| n == 0) {
                    args.extend(strings(["-map", "0:a:0", "-vn", "-sn", "-dn", "-af"]));
                    args.push(format!("aresample={RATE}:async=1:first_pts=0,aformat=channel_layouts=stereo,{}", exactly(&seconds(length_ms))));
                    args.extend(strings(["-c:a", "pcm_s16le", "-map_metadata", "-1"]));
                    args.push(path.to_string_lossy().into_owned());
                }
                pass.run(args, &format!("cutting shot `{}` failed", shot.id)).await?;
                if pass.wrote(path).await? == 0 {
                    return Err(ThunkExecutionError::new(error_codes::TOOL_FAILED, format!("shot `{}` came out empty", shot.id)).with_details(json!({"shot": shot.id})));
                }
            }
            if let Some((path, laid)) = sound {
                pass.wrote(&path).await?;
                sound_files.push((path, laid));
            }
            if head > 0 {
                let joined = ctx.temp_dir.join(format!("join-{i}.mkv"));
                let mut args = strings(["-v", "error", "-nostdin", "-y"]);
                for path in [ctx.temp_dir.join(format!("tail-{}.mkv", i - 1)), file("head")] {
                    args.extend(["-i".into(), path.to_string_lossy().into_owned()]);
                }
                let count = counted(list.output.fps);
                let transition = shot.join.transition().expect("an overlapping join");
                args.extend(["-filter_complex".into(), format!("[0:v]{count}[a];[1:v]{count}[b];[a][b]xfade=transition={transition}:duration={:.6}:offset=0[v]", head as f64 / fps)]);
                args.extend(["-map".into(), "[v]".into(), "-frames:v".into(), head.to_string()]);
                args.extend(working_picture(&joined));
                pass.run(args, &format!("joining shot `{}` failed", shot.id)).await?;
                pass.wrote(&joined).await?;
                strung.push(format!("file join-{i}.mkv\n"));
            }
            if tail > head {
                strung.push(format!("file shot-{i}.mkv\n"));
            }
        }

        // second pass: joined, with the sound laid under it
        let pictures = ctx.temp_dir.join("pictures.txt");
        tokio::fs::write(&pictures, format!("ffconcat version 1.0\n{}", strung.concat())).await.map_err(|err| crate::native::internal_error(format!("write the list of pieces: {err}")))?;
        let mut args = strings(["-v", "error", "-nostdin", "-y", "-f", "concat", "-i"]);
        args.push(pictures.to_string_lossy().into_owned());
        let mut next = 1;
        for (path, laid) in sound_files {
            args.extend(["-i".into(), path.to_string_lossy().into_owned()]);
            own.push((next, laid));
            next += 1;
        }
        let (mut music, mut voice) = (Vec::new(), Vec::new());
        let mut laid_tracks = Vec::new();
        for track in &list.tracks {
            let Opened { input, facts } = &opened[track.source.as_str()];
            let need = track.end_ms - track.start_ms;
            let have = if facts.duration_ms > 0 { facts.duration_ms.saturating_sub(track.in_ms) } else { need };
            if have == 0 {
                return Err(refuse(format!("track `{}` is entered after its end", track.id), json!({"track": track.id, "length_ms": facts.duration_ms})));
            }
            let plays = need.min(have);
            if plays < need {
                warnings.push(json!({"code": "track_short", "track": track.id, "have_ms": have, "need_ms": need}));
            }
            args.extend(["-ss".into(), seconds(track.in_ms as f64), "-t".into(), seconds(plays as f64)]);
            args.extend(input_args(input));
            let laid = Laid {
                at_ms: track.start_ms as f64,
                length_ms: plays as f64,
                gain_db: track.gain_db,
                fade_in_ms: (track.fade_in_ms as f64).min(plays as f64 / 2.0),
                fade_out_ms: (track.fade_out_ms as f64).min(plays as f64 / 2.0).max(DECLICK_MS),
                quiet: track.quiet.iter().map(|q| ((q.start_ms - track.start_ms) as f64, (q.end_ms - track.start_ms) as f64, q.gain_db)).collect(),
            };
            laid_tracks.push(json!({"id": track.id, "start_ms": track.start_ms, "end_ms": track.start_ms + plays}));
            if track.kind == TrackKind::Music { &mut music } else { &mut voice }.push((next, laid));
            next += 1;
        }
        let (sound, sound_out) = sound_graph(&own, &music, &voice, film_ms);
        let captions = caption_filter(ctx, &list, &placed).await?;
        args.extend(graph_file(ctx, "filter_complex", "graph.txt", &format!("[0:v]{}{captions}[film];{sound}", counted(list.output.fps))).await?);
        args.extend(["-map".into(), "[film]".into(), "-map".into(), format!("[{sound_out}]")]);
        args.extend(["-frames:v".into(), film.to.to_string()]);
        args.extend(strings([
            "-c:v", "libx264", "-preset", "fast", "-crf", "20", "-profile:v", "high", "-pix_fmt", "yuv420p",
            "-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709", "-color_range", "tv",
            "-c:a", "aac", "-b:a", "192k", "-ar", "48000", "-ac", "2", "-map_metadata", "-1",
            "-fflags", "+bitexact", "-flags:v", "+bitexact", "-flags:a", "+bitexact", "-movflags", "+faststart",
        ]));
        args.extend(["-g".into(), (list.output.fps * 2).to_string(), "-threads".into(), encoder_threads()]);
        let path = ctx.temp_dir.join("film.mp4");
        args.push(path.to_string_lossy().into_owned());
        pass.run(args, "joining the shots failed").await?;
        let bytes = pass.wrote(&path).await?;
        if bytes > ctx.limits.max_output_bytes {
            return Err(resource_limit(format!("the film is {bytes} bytes, at most {}", ctx.limits.max_output_bytes), json!({"bytes": bytes, "max_output_bytes": ctx.limits.max_output_bytes})));
        }

        // looked at before it is handed over: every frame decodes, and there are as many as the edit list says
        let made = ToolInput {
            location: path.to_string_lossy().into_owned(),
            size: bytes,
            protocols: crate::native::FILE_PROTOCOL_WHITELIST,
            secrets: Vec::new(),
            lease: None,
        };
        let facts = facts_of(ctx, &made, true).await?;
        let mut check = strings(["-v", "error", "-nostdin", "-xerror"]);
        check.extend(input_args(&made));
        check.extend(strings(["-f", "null", "-"]));
        pass.run(check, "the finished film does not decode").await?;
        let off = facts.video_frames.abs_diff(film.to);
        if !facts.video || !facts.audio || off > 1 || (facts.width, facts.height) != (list.output.width, list.output.height) {
            return Err(ThunkExecutionError::new(error_codes::TOOL_FAILED, "the finished film is not what the edit list says").with_details(json!({
                "frames": facts.video_frames, "expected_frames": film.to, "width": facts.width, "height": facts.height,
                "has_video": facts.video, "has_audio": facts.audio,
            })));
        }
        let name = if list.name.trim().is_empty() { "film.mp4" } else { list.name.trim() };
        let artifact = ctx.io.put_artifact_file(&ctx.artifact_key("film.mp4"), name, "video/mp4", &path).await?;
        let shots: Vec<Value> = list
            .shots
            .iter()
            .zip(&placed)
            .map(|(shot, p)| json!({"id": shot.id, "start_ms": p.start_ms, "end_ms": p.end_ms}))
            .collect();
        Ok(NativeOutcome::new(json!({
            "film_obj_id": artifact.obj_id,
            "bytes": artifact.size,
            "duration_ms": facts.duration_ms,
            "width": facts.width,
            "height": facts.height,
            "fps": list.output.fps,
            "frames": facts.video_frames,
            "video_codec": facts.video_codec,
            "audio_codec": facts.audio_codec,
            "shots": shots,
            "tracks": laid_tracks,
            "warnings": warnings,
            "temp_bytes": pass.temp_bytes,
        }))
        .with_artifacts(vec![artifact.obj_id]))
    }
}
