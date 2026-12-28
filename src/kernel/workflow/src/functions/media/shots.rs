//! What smart video editing looks at and listens to (notepads/smart-video-editing-todo.md B2, B3):
//!
//! - `media.sample_frames` takes stills of a video where something may be going on: every so often over its whole
//!   length, and where the picture or the sound changes (`survey`), or closely over given stretches (`windows`). Each
//!   still says when it was asked for and the moment it was really taken at.
//! - `media.cut_audio` cuts the sound of a video, whole or in given stretches, for speech recognition.
//! - `media.heard` turns what was recognised into lines on the video's own time line, with how exact each is.
//! - `media.piece` measures a recording, or cuts out exactly the piece of a video that may be passed on.
//!
//! Pictures and speech are two runs (`media.shots`, `media.speech`): a Zone without speech recognition still sees.

use super::audio::{parse_segment_list, segment_phrases, SEGMENT_MIME};
use super::montage::{facts_of, graph_file, photo_facts_of, Facts};
use super::video::{input_args, photo_input_args, scale_filter};
use super::{function, resource_limit, tool_output_error, tools, CUT_AUDIO, HEARD, PIECE, SAMPLE_FRAMES, STDOUT_LIMIT};
use crate::native::{internal_error, invalid_params, param_str, param_u64, ExecutionLane, NativeContext, NativeFunction, NativeOutcome, ToolInput};
use async_trait::async_trait;
use buckyos_api::{error_codes, FunctionObject, ThunkExecutionError};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// `[from_ms, to_ms)` of the original.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub struct Window {
    pub from_ms: u64,
    pub to_ms: u64,
}

/// Stills closer than this show the same thing.
const NEAR_MS: u64 = 250;
/// The survey's own look at the picture: this many small frames a second.
const PROBE_FPS: u64 = 5;
/// …and at the loudness of the sound, in stretches this long.
const LEVEL_MS: u64 = 200;
pub const MAX_WINDOWS: usize = 64;

fn windows_schema() -> Value {
    json!({"type": "array", "items": {"type": "object", "required": ["from_ms", "to_ms"], "additionalProperties": false, "properties": {
        "from_ms": {"type": "integer", "minimum": 0}, "to_ms": {"type": "integer", "minimum": 1}
    }}})
}

/// The windows asked for, in order, cut to the video, the ones that touch made one.
pub fn windows_param(params: &Value, duration_ms: u64) -> Result<Vec<Window>, ThunkExecutionError> {
    let mut windows: Vec<Window> = serde_json::from_value(params.get("windows").cloned().unwrap_or_else(|| json!([])))
        .map_err(|err| invalid_params(format!("windows: {err}")))?;
    if windows.len() > MAX_WINDOWS {
        return Err(resource_limit(format!("{} windows, at most {MAX_WINDOWS}", windows.len()), json!({"windows": windows.len(), "max": MAX_WINDOWS})));
    }
    if windows.iter().any(|w| w.to_ms <= w.from_ms) {
        return Err(invalid_params("a window ends after it starts"));
    }
    windows.sort_by_key(|w| (w.from_ms, w.to_ms));
    let mut out: Vec<Window> = Vec::new();
    for w in windows {
        let w = Window { from_ms: w.from_ms, to_ms: if duration_ms > 0 { w.to_ms.min(duration_ms) } else { w.to_ms } };
        if w.to_ms <= w.from_ms {
            continue;
        }
        match out.last_mut() {
            Some(last) if w.from_ms <= last.to_ms => last.to_ms = last.to_ms.max(w.to_ms),
            _ => out.push(w),
        }
    }
    Ok(out)
}

// ---------- media.sample_frames ----------

pub fn sample_frames_function_object() -> FunctionObject {
    function(
        SAMPLE_FRAMES,
        true,
        &["content_id"],
        json!({
            "type": "object",
            "required": ["content_id", "mode", "interval_ms", "max_frames", "frame_max_edge", "max_duration_ms"],
            "additionalProperties": false,
            "properties": {
                "content_id": {"type": "string"},
                "mode": {"type": "string", "enum": ["survey", "windows", "photo"]},
                "interval_ms": {"type": "integer", "minimum": 100},
                "windows": windows_schema(),
                "max_frames": {"type": "integer", "minimum": 1},
                "frame_max_edge": {"type": "integer", "minimum": 64},
                "max_duration_ms": {"type": "integer", "minimum": 1}
            }
        }),
        "media.sampled_frames",
        sample_frames_result_schema(),
    )
}

pub fn sample_frames_result_schema() -> Value {
    json!({
        "type": "object",
        "required": ["frames", "media", "covered", "gaps"],
        "properties": {
            "frames": {"type": "array", "items": {
                "type": "object",
                "required": ["index", "asked_ms", "time_ms", "reason", "image_obj_id", "width", "height"],
                "properties": {
                    "index": {"type": "integer"}, "asked_ms": {"type": "integer"}, "time_ms": {"type": "integer"},
                    "reason": {"type": "string", "enum": ["cover", "change", "sound", "window", "photo"]},
                    "image_obj_id": {"type": "string"}, "width": {"type": "integer"}, "height": {"type": "integer"}
                }
            }},
            "media": {"type": "object"},
            "covered": {"type": "array", "items": {"type": "object"}},
            "gaps": {"type": "array", "items": {"type": "object"}}
        }
    })
}

/// A moment to take a still at, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub at_ms: u64,
    pub reason: &'static str,
}

/// `(time_ms, value)` of every frame a `metadata=print` filter wrote.
pub fn parse_levels(text: &str) -> Vec<(u64, f64)> {
    let mut out = Vec::new();
    let mut at = None;
    for line in text.lines() {
        if let Some((_, time)) = line.split_once("pts_time:") {
            at = time.split_whitespace().next().and_then(|t| t.parse::<f64>().ok()).filter(|t| *t >= 0.0);
        } else if let (Some(time), Some((_, value))) = (at, line.split_once('=')) {
            let value = value.trim().parse::<f64>().ok().filter(|v| v.is_finite()).unwrap_or(-120.0);
            out.push(((time * 1000.0).round() as u64, value));
            at = None;
        }
    }
    out
}

/// Where `levels` stand out of their own usual: the onset, the peak and every `step_ms` between, of each stretch above
/// `median + spread`. The spread follows the material, so that a hand-held video is not all change.
pub fn standouts(levels: &[(u64, f64)], least: f64, step_ms: u64) -> Vec<u64> {
    if levels.len() < 3 {
        return Vec::new();
    }
    let middle = |mut values: Vec<f64>| {
        values.sort_by(f64::total_cmp);
        values[values.len() / 2]
    };
    let median = middle(levels.iter().map(|(_, v)| *v).collect());
    let spread = middle(levels.iter().map(|(_, v)| (v - median).abs()).collect());
    let line = median + (spread * 4.0).max(least);
    let mut out = Vec::new();
    let mut i = 0;
    while i < levels.len() {
        if levels[i].1 <= line {
            i += 1;
            continue;
        }
        let start = i;
        while i < levels.len() && levels[i].1 > line {
            i += 1;
        }
        let stretch = &levels[start..i];
        let peak = stretch.iter().max_by(|a, b| a.1.total_cmp(&b.1)).expect("not empty").0;
        let (from, to) = (stretch[0].0, stretch[stretch.len() - 1].0);
        out.push(from);
        out.push(peak);
        out.extend((1..).map(|k| from + k * step_ms).take_while(|t| *t < to));
        // what the change led to
        if let Some(after) = levels.get(i) {
            out.push(after.0);
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// The survey's moments: the coverage first, then as many of the standouts as the budget leaves, spread over the whole
/// length and not beside a still that is taken anyway.
pub fn survey_targets(duration_ms: u64, interval_ms: u64, changes: &[u64], sounds: &[u64], max: usize) -> Vec<Target> {
    let mut interval = interval_ms.max(100);
    // a long video is covered more thinly rather than only in part
    let half = (max / 2).max(1) as u64;
    if duration_ms / interval > half {
        interval = duration_ms.div_ceil(half);
    }
    let mut out: Vec<Target> = (0..).map(|k| k * interval + interval / 2).take_while(|t| *t < duration_ms).map(|at_ms| Target { at_ms, reason: "cover" }).collect();
    if out.is_empty() {
        out.push(Target { at_ms: duration_ms / 2, reason: "cover" });
    }
    let mut extra: Vec<Target> = changes.iter().map(|t| Target { at_ms: *t, reason: "change" }).chain(sounds.iter().map(|t| Target { at_ms: *t, reason: "sound" })).filter(|t| t.at_ms < duration_ms).collect();
    extra.sort_by_key(|t| t.at_ms);
    let left = max.saturating_sub(out.len());
    let mut kept: Vec<Target> = Vec::new();
    for t in extra {
        let near = |o: &Target| o.at_ms.abs_diff(t.at_ms) < NEAR_MS;
        if !out.iter().any(near) && !kept.last().is_some_and(near) {
            kept.push(t);
        }
    }
    if kept.len() > left {
        let step = kept.len() as f64 / left.max(1) as f64;
        kept = (0..left).map(|i| kept[(i as f64 * step) as usize]).collect();
    }
    out.extend(kept);
    out.sort_by_key(|t| t.at_ms);
    out
}

/// The moments of closely looked-at windows, both ends included, as far as `max` reaches; what is left over comes back
/// as gaps for another run. A frame lasts `frame_ms`: the last one asked for is the last that begins inside, not the
/// first after the end, which may show what the original cuts to there.
pub fn window_targets(windows: &[Window], interval_ms: u64, frame_ms: u64, max: usize) -> (Vec<Target>, Vec<Window>, Vec<Window>) {
    let step = interval_ms.max(100);
    let (mut out, mut covered, mut gaps) = (Vec::new(), Vec::new(), Vec::new());
    for w in windows {
        let last = w.to_ms.saturating_sub(frame_ms.max(1)).max(w.from_ms);
        let mut times: Vec<u64> = (0..).map(|k| w.from_ms + k * step).take_while(|t| *t < last).collect();
        if times.last().is_some_and(|t| last - t < NEAR_MS / 2) && times.len() > 1 {
            times.pop();
        }
        times.push(last);
        let room = max.saturating_sub(out.len());
        if room == 0 {
            gaps.push(*w);
            continue;
        }
        if times.len() > room {
            let cut = times[room];
            times.truncate(room);
            covered.push(Window { from_ms: w.from_ms, to_ms: cut });
            gaps.push(Window { from_ms: cut, to_ms: w.to_ms });
        } else {
            covered.push(*w);
        }
        out.extend(times.into_iter().map(|at_ms| Target { at_ms, reason: "window" }));
    }
    (out, covered, gaps)
}

/// A frame is taken where the video first reaches a target.
pub fn pick_expression(targets: &[u64]) -> String {
    targets.iter().map(|t| {
        let at = *t as f64 / 1000.0;
        // half a millisecond of grace for time stamps that were rounded
        format!("gte(t+0.0005,{at:.3})*not(gte(prev_t+0.0005,{at:.3}))")
    }).collect::<Vec<_>>().join("+")
}

async fn levels(ctx: &NativeContext, input: &ToolInput, args: Vec<String>) -> Result<Vec<(u64, f64)>, ThunkExecutionError> {
    let ffmpeg = ctx.tool_path(tools::FFMPEG)?;
    let mut all: Vec<String> = ["-v", "error", "-nostdin"].map(String::from).to_vec();
    all.extend(input_args(input));
    all.extend(args);
    all.extend(["-f", "null", "-"].map(String::from));
    let out = ctx.run_tool(&ffmpeg, &all, STDOUT_LIMIT).await?;
    if !out.success {
        return Err(tool_output_error(&out, "looking the original through failed"));
    }
    Ok(parse_levels(&out.stdout_string()))
}

async fn picture_changes(ctx: &NativeContext, input: &ToolInput) -> Result<Vec<(u64, f64)>, ThunkExecutionError> {
    let filter = format!("fps={PROBE_FPS},scale=160:-2:flags=fast_bilinear,format=gray,signalstats,metadata=mode=print:key=lavfi.signalstats.YDIF:file=-");
    levels(ctx, input, vec!["-map".into(), "0:v:0".into(), "-an".into(), "-sn".into(), "-dn".into(), "-vf".into(), filter]).await
}

async fn loudness(ctx: &NativeContext, input: &ToolInput) -> Result<Vec<(u64, f64)>, ThunkExecutionError> {
    let filter = format!(
        "aresample=8000,aformat=channel_layouts=mono,asetnsamples=n={},astats=metadata=1:reset=1,ametadata=mode=print:key=lavfi.astats.Overall.RMS_level:file=-",
        8 * LEVEL_MS
    );
    levels(ctx, input, vec!["-map".into(), "0:a:0".into(), "-vn".into(), "-sn".into(), "-dn".into(), "-af".into(), filter]).await
}

/// One decoding pass over `[from, to)`: the frame at each target as a JPEG, with its real time. A target past the last
/// frame gives none.
async fn take(ctx: &NativeContext, input: &ToolInput, span: Window, targets: &[Target], edge: u32, group: usize) -> Result<Vec<(Target, u64, std::path::PathBuf)>, ThunkExecutionError> {
    let ffmpeg = ctx.tool_path(tools::FFMPEG)?;
    // a little before the window, so that the frame shown at its first moment is among those decoded
    let lead = span.from_ms.min(200);
    let start = span.from_ms - lead;
    let times: Vec<u64> = targets.iter().map(|t| t.at_ms - start).collect();
    let filter = format!("select='{}',{},signalstats,metadata=mode=print:key=lavfi.signalstats.YAVG:file=-", pick_expression(&times), scale_filter(edge));
    let mut args: Vec<String> = ["-v", "error", "-nostdin", "-y"].map(String::from).to_vec();
    if targets.first().is_some_and(|t| t.reason == "photo") {
        args.extend(photo_input_args(input));
        args.extend(["-frames:v", "1", "-map_metadata", "-1"].map(String::from));
    } else {
        args.extend(["-ss".into(), format!("{:.3}", start as f64 / 1000.0), "-t".into(), format!("{:.3}", (span.to_ms - start) as f64 / 1000.0 + 0.2)]);
        args.extend(input_args(input));
    }
    args.extend(["-map", "0:v:0", "-an", "-sn", "-dn"].map(String::from));
    args.extend(graph_file(ctx, "filter:v", &format!("pick-{group}.txt"), &filter).await?);
    let pattern = ctx.temp_dir.join(format!("still-{group}-%05d.jpg"));
    args.extend(["-fps_mode".into(), "passthrough".into(), "-q:v".into(), "3".into(), pattern.to_string_lossy().into_owned()]);
    let out = ctx.run_tool(&ffmpeg, &args, STDOUT_LIMIT).await?;
    if !out.success {
        return Err(tool_output_error(&out, "taking the stills failed"));
    }
    let taken = parse_levels(&out.stdout_string());
    let mut left = targets.iter().peekable();
    let mut stills = Vec::new();
    for (n, (time, _)) in taken.into_iter().enumerate() {
        let at = time + start;
        // one frame can answer several targets: it stands for the first
        let Some(first) = left.next_if(|t| t.at_ms <= at + 1) else { continue };
        while left.next_if(|t| t.at_ms <= at + 1).is_some() {}
        // of a video without a steady rate the last target may still be reached after the end
        if at >= span.to_ms && !stills.is_empty() {
            continue;
        }
        stills.push((*first, at, ctx.temp_dir.join(format!("still-{group}-{:05}.jpg", n + 1))));
    }
    Ok(stills)
}

/// What a reader of the index is told about the original.
pub fn media_facts(facts: &Facts) -> Value {
    json!({
        "duration_ms": facts.duration_ms, "width": facts.width, "height": facts.height, "rotation": facts.rotation,
        "fps": (facts.fps * 100.0).round() / 100.0, "has_audio": facts.audio, "hdr": facts.hdr,
        "video_codec": facts.video_codec, "audio_codec": facts.audio_codec,
    })
}

pub struct SampleFrames;

impl SampleFrames {
    pub const TOOLS: &'static [&'static str] = &[tools::FFPROBE, tools::FFMPEG];
}

#[async_trait]
impl NativeFunction for SampleFrames {
    fn tools(&self) -> &'static [&'static str] {
        Self::TOOLS
    }

    fn lane(&self) -> ExecutionLane {
        ExecutionLane::Video
    }

    async fn invoke(&self, ctx: &NativeContext, params: &Value) -> Result<NativeOutcome, ThunkExecutionError> {
        ctx.require_tools(Self::TOOLS)?;
        let content_id = param_str(params, "content_id")?;
        let mode = param_str(params, "mode")?;
        let photo = mode == "photo";
        let interval_ms = param_u64(params, "interval_ms")?;
        let max = (param_u64(params, "max_frames")? as usize).min(ctx.limits.max_frames as usize).max(1);
        let edge = u32::try_from(param_u64(params, "frame_max_edge")?).unwrap_or(u32::MAX);
        let max_duration_ms = param_u64(params, "max_duration_ms")?;
        let input = ctx.open_tool_input(content_id, if photo { "photo" } else { "input.video" }).await?;
        let facts = if photo {
            let mut facts = photo_facts_of(ctx, &input).await?;
            facts.duration_ms = 3000;
            facts
        } else {
            facts_of(ctx, &input, false).await?
        };
        if !facts.video {
            return Err(ThunkExecutionError::new(super::UNSUPPORTED_MEDIA, "the file has no picture").with_details(json!({"media": media_facts(&facts)})));
        }
        if facts.duration_ms == 0 || facts.duration_ms > max_duration_ms {
            return Err(resource_limit(
                format!("video duration {} ms is outside 1…{max_duration_ms}", facts.duration_ms),
                json!({"duration_ms": facts.duration_ms, "max_duration_ms": max_duration_ms}),
            ));
        }
        let whole = Window { from_ms: 0, to_ms: facts.duration_ms };
        let (groups, covered, gaps): (Vec<(Window, Vec<Target>)>, Vec<Window>, Vec<Window>) = if photo {
            (vec![(whole, vec![Target { at_ms: 0, reason: "photo" }])], vec![whole], Vec::new())
        } else if mode == "survey" {
            let changes = standouts(&picture_changes(ctx, &input).await?, 1.5, 1000);
            // a video whose sound cannot be read is still looked at
            let sounds = if facts.audio { loudness(ctx, &input).await.map(|l| standouts(&l, 10.0, 2000)).unwrap_or_default() } else { Vec::new() };
            (vec![(whole, survey_targets(facts.duration_ms, interval_ms, &changes, &sounds, max))], vec![whole], Vec::new())
        } else {
            let windows = windows_param(params, facts.duration_ms)?;
            if windows.is_empty() {
                return Err(invalid_params("no window lies in the video").with_details(json!({"duration_ms": facts.duration_ms})));
            }
            let frame_ms = if facts.fps > 0.0 { (1000.0 / facts.fps).ceil() as u64 } else { 1 };
            let (targets, covered, gaps) = window_targets(&windows, interval_ms, frame_ms, max);
            let groups = covered.iter().map(|w| (*w, targets.iter().copied().filter(|t| t.at_ms >= w.from_ms && t.at_ms < w.to_ms).collect())).collect();
            (groups, covered, gaps)
        };
        let mut frames = Vec::new();
        let mut refs = Vec::new();
        for (group, (span, targets)) in groups.iter().enumerate() {
            for (target, time_ms, path) in take(ctx, &input, *span, targets, edge, group).await? {
                ctx.check_cancelled()?;
                let (width, height) = image::ImageReader::open(&path)
                    .and_then(|r| r.into_dimensions().map_err(std::io::Error::other))
                    .map_err(|err| internal_error(format!("read a still: {err}")))?;
                let name = format!("at-{time_ms}.jpg");
                let artifact = ctx.io.put_artifact_file(&ctx.artifact_key(&name), &name, "image/jpeg", &path).await?;
                let _ = tokio::fs::remove_file(&path).await;
                frames.push(json!({
                    "index": frames.len(), "asked_ms": target.at_ms, "time_ms": time_ms, "reason": target.reason,
                    "image_obj_id": artifact.obj_id, "width": width, "height": height,
                }));
                refs.push(artifact.obj_id);
            }
        }
        if frames.is_empty() {
            return Err(ThunkExecutionError::new(error_codes::TOOL_FAILED, "no picture could be taken of the video").with_details(json!({"media": media_facts(&facts)})));
        }
        let mut media = media_facts(&facts);
        if photo {
            media["photo"] = json!(true);
        }
        Ok(NativeOutcome::new(json!({"frames": frames, "media": media, "covered": covered, "gaps": gaps})).with_artifacts(refs))
    }
}

// ---------- media.cut_audio ----------

pub fn cut_audio_function_object() -> FunctionObject {
    function(
        CUT_AUDIO,
        true,
        &["content_id"],
        json!({
            "type": "object",
            "required": ["content_id", "segment_ms", "max_duration_ms"],
            "additionalProperties": false,
            "properties": {
                "content_id": {"type": "string"},
                "segment_ms": {"type": "integer", "minimum": 5000},
                "windows": windows_schema(),
                "timestamps": {"type": "string", "enum": ["none", "segment", "word"]},
                "max_duration_ms": {"type": "integer", "minimum": 1}
            }
        }),
        "media.audio_segments",
        super::audio::split_audio_result_schema(),
    )
}

pub struct CutAudio;

impl CutAudio {
    pub const TOOLS: &'static [&'static str] = &[tools::FFPROBE, tools::FFMPEG];
}

#[async_trait]
impl NativeFunction for CutAudio {
    fn tools(&self) -> &'static [&'static str] {
        Self::TOOLS
    }

    fn lane(&self) -> ExecutionLane {
        ExecutionLane::Video
    }

    async fn invoke(&self, ctx: &NativeContext, params: &Value) -> Result<NativeOutcome, ThunkExecutionError> {
        ctx.require_tools(Self::TOOLS)?;
        let content_id = param_str(params, "content_id")?;
        let segment_ms = param_u64(params, "segment_ms")?.max(5000);
        let max_duration_ms = param_u64(params, "max_duration_ms")?;
        // asked for with each segment: not every recogniser gives times, and one that does not refuses the request
        let timestamps = params.get("timestamps").and_then(Value::as_str).filter(|t| *t != "none");
        let input = ctx.open_tool_input(content_id, "input.media").await?;
        let facts = facts_of(ctx, &input, false).await?;
        let absent = json!({"status": "absent", "duration_ms": facts.duration_ms, "segments": [], "asr_items": []});
        if !facts.audio {
            return Ok(NativeOutcome::new(absent));
        }
        if facts.duration_ms > max_duration_ms {
            return Err(resource_limit(
                format!("audio duration {} ms exceeds the limit of {max_duration_ms} ms", facts.duration_ms),
                json!({"duration_ms": facts.duration_ms, "max_duration_ms": max_duration_ms}),
            ));
        }
        let mut windows = windows_param(params, facts.duration_ms)?;
        if windows.is_empty() {
            windows.push(Window { from_ms: 0, to_ms: facts.duration_ms.max(1) });
        }
        let ffmpeg = ctx.tool_path(tools::FFMPEG)?;
        let (mut segments, mut items, mut refs) = (Vec::new(), Vec::new(), Vec::new());
        for (w, window) in windows.iter().enumerate() {
            let dir = ctx.temp_dir.join(format!("window-{w}"));
            tokio::fs::create_dir_all(&dir).await.map_err(|err| internal_error(format!("create {}: {err}", dir.display())))?;
            let list = dir.join("list.csv");
            let second = |ms: u64| format!("{:.3}", ms as f64 / 1000.0);
            let mut args: Vec<String> = ["-v", "error", "-nostdin", "-y"].map(String::from).to_vec();
            args.extend(["-ss".into(), second(window.from_ms), "-t".into(), second(window.to_ms - window.from_ms)]);
            args.extend(input_args(&input));
            args.extend(
                [
                    "-map", "0:a:0", "-vn", "-sn", "-dn", "-af", "aresample=16000:async=1:first_pts=0", "-ac", "1", "-c:a", "libmp3lame", "-b:a", "48k",
                    "-map_metadata", "-1", "-flags:a", "+bitexact", "-f", "segment", "-segment_format", "mp3",
                    "-segment_format_options", "id3v2_version=0:write_xing=0", "-reset_timestamps", "1", "-segment_list_type", "csv",
                ]
                .map(String::from),
            );
            args.extend(["-segment_time".into(), second(segment_ms), "-segment_list".into(), list.to_string_lossy().into_owned(), dir.join("seg-%04d.mp3").to_string_lossy().into_owned()]);
            let out = ctx.run_tool(&ffmpeg, &args, 64 * 1024).await?;
            if !out.success {
                return Err(tool_output_error(&out, "cutting the sound failed"));
            }
            let listed = tokio::fs::read_to_string(&list).await.map_err(|_| tool_output_error(&out, "cutting the sound wrote no list"))?;
            for (file, start_ms, end_ms) in parse_segment_list(&listed) {
                if segments.len() >= super::audio::MAX_SEGMENTS {
                    return Err(resource_limit(format!("more than {} segments", super::audio::MAX_SEGMENTS), json!({"max_segments": super::audio::MAX_SEGMENTS})));
                }
                let index = segments.len() + 1;
                let name = format!("segment-{index:04}.mp3");
                let artifact = ctx.io.put_artifact_file(&ctx.artifact_key(&format!("segments/{index:04}.mp3")), &name, SEGMENT_MIME, &dir.join(&file)).await?;
                segments.push(json!({
                    "index": index, "start_ms": window.from_ms + start_ms, "end_ms": (window.from_ms + end_ms).min(window.to_ms),
                    "audio_obj_id": artifact.obj_id, "bytes": artifact.size,
                }));
                let mut item = json!({"audio": {"kind": "named_object", "obj_id": artifact.obj_id}});
                if let Some(timestamps) = timestamps {
                    item["timestamps"] = json!(timestamps);
                }
                items.push(item);
                refs.push(artifact.obj_id);
            }
        }
        if segments.is_empty() {
            return Ok(NativeOutcome::new(absent));
        }
        Ok(NativeOutcome::new(json!({
            "status": "ok", "duration_ms": facts.duration_ms, "codec": facts.audio_codec, "segments": segments, "asr_items": items,
        }))
        .with_artifacts(refs))
    }
}

// ---------- media.heard ----------

pub fn heard_function_object() -> FunctionObject {
    function(
        HEARD,
        true,
        &[],
        json!({
            "type": "object",
            "required": ["split", "asr"],
            "additionalProperties": false,
            "properties": {"split": {"type": "object"}, "asr": {"type": "array"}}
        }),
        "media.heard",
        heard_result_schema(),
    )
}

pub fn heard_result_schema() -> Value {
    json!({
        "type": "object",
        "required": ["status", "duration_ms", "lines", "segments"],
        "properties": {
            "status": {"type": "string", "enum": ["ok", "no_speech", "absent"]},
            "duration_ms": {"type": "integer"},
            "lines": {"type": "array", "items": {"type": "object", "required": ["start_ms", "end_ms", "text", "precision"], "properties": {
                "start_ms": {"type": "integer"}, "end_ms": {"type": "integer"}, "text": {"type": "string"},
                "precision": {"type": "string", "enum": ["phrase", "segment"]}
            }}},
            "segments": {"type": "array", "items": {"type": "object"}}
        }
    })
}

/// The lines heard, on the original's time line. `phrase`: the recogniser gave this line its own times. `segment`: it
/// only gave the text of the whole stretch, so the times say no more than that it was said somewhere in it.
pub fn heard(split: &Value, asr: &[Value]) -> Result<Value, ThunkExecutionError> {
    let segments = split.get("segments").and_then(Value::as_array).cloned().unwrap_or_default();
    if segments.len() != asr.len() {
        return Err(invalid_params(format!("{} segments but {} speech recognition results", segments.len(), asr.len())));
    }
    let mut lines = Vec::new();
    let mut spans = Vec::new();
    for (segment, answer) in segments.iter().zip(asr) {
        let at = |key: &str| segment.get(key).and_then(Value::as_u64).unwrap_or(0);
        let (start, end) = (at("start_ms"), at("end_ms"));
        let timed = answer.get("segments").and_then(Value::as_array).is_some_and(|list| {
            list.iter().any(|s| s.get("start_seconds").is_some_and(Value::is_number) && s.get("end_seconds").and_then(Value::as_f64).is_some_and(|e| e > 0.0))
        });
        let phrases = segment_phrases(answer, start, end);
        spans.push(json!({"start_ms": start, "end_ms": end, "speech": !phrases.is_empty(), "audio_obj_id": segment.get("audio_obj_id")}));
        lines.extend(phrases.into_iter().map(|p| json!({
            "start_ms": p.start_ms, "end_ms": p.end_ms, "text": p.text, "precision": if timed { "phrase" } else { "segment" },
        })));
    }
    let status = match split.get("status").and_then(Value::as_str) {
        Some("absent") => "absent",
        _ if lines.is_empty() => "no_speech",
        _ => "ok",
    };
    Ok(json!({"status": status, "duration_ms": split.get("duration_ms").and_then(Value::as_u64).unwrap_or(0), "lines": lines, "segments": spans}))
}

pub struct Heard;

#[async_trait]
impl NativeFunction for Heard {
    fn lane(&self) -> ExecutionLane {
        ExecutionLane::Light
    }

    async fn invoke(&self, _ctx: &NativeContext, params: &Value) -> Result<NativeOutcome, ThunkExecutionError> {
        let split = params.get("split").cloned().unwrap_or(Value::Null);
        let asr = params.get("asr").and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(NativeOutcome::new(heard(&split, &asr)?))
    }
}

// ---------- media.piece ----------

pub fn piece_function_object() -> FunctionObject {
    function(
        PIECE,
        true,
        &["content_id"],
        json!({
            "type": "object",
            "required": ["content_id", "as", "from_ms", "to_ms", "keep_sound"],
            "additionalProperties": false,
            "properties": {
                "content_id": {"type": "string"},
                "as": {"type": "string", "enum": ["length", "first_frame", "last_frame", "clip"]},
                "from_ms": {"type": "integer", "minimum": 0},
                "to_ms": {"type": "integer", "minimum": 0},
                "keep_sound": {"type": "boolean"}
            }
        }),
        "media.piece",
        piece_result_schema(),
    )
}

pub fn piece_result_schema() -> Value {
    json!({
        "type": "object",
        "required": ["duration_ms", "media"],
        "properties": {"duration_ms": {"type": "integer"}, "media": {"type": "object"}, "obj_id": {"type": "string"}, "mime": {"type": "string"}, "bytes": {"type": "integer"}}
    })
}

/// How long a recording plays, or exactly the piece of a video somebody was allowed to pass on: the frame a stretch
/// begins or ends with, or the stretch as a clip of its own — nothing around it, no metadata (where and when it was
/// filmed, with what), and no sound unless that was allowed too.
pub struct Piece;

impl Piece {
    pub const TOOLS: &'static [&'static str] = &[tools::FFPROBE, tools::FFMPEG];
}

#[async_trait]
impl NativeFunction for Piece {
    fn tools(&self) -> &'static [&'static str] {
        Self::TOOLS
    }

    fn lane(&self) -> ExecutionLane {
        ExecutionLane::Video
    }

    async fn invoke(&self, ctx: &NativeContext, params: &Value) -> Result<NativeOutcome, ThunkExecutionError> {
        ctx.require_tools(Self::TOOLS)?;
        let content_id = param_str(params, "content_id")?;
        let (what, from_ms, to_ms) = (param_str(params, "as")?, param_u64(params, "from_ms")?, param_u64(params, "to_ms")?);
        let keep_sound = params.get("keep_sound").and_then(Value::as_bool).unwrap_or(false);
        let input = ctx.open_tool_input(content_id, "input.media").await?;
        let facts = facts_of(ctx, &input, false).await?;
        if what == "length" {
            return Ok(NativeOutcome::new(json!({"duration_ms": facts.duration_ms, "media": media_facts(&facts)})));
        }
        if !facts.video || to_ms <= from_ms || (facts.duration_ms > 0 && to_ms > facts.duration_ms + 250) {
            return Err(invalid_params("the piece lies in the video").with_details(json!({"from_ms": from_ms, "to_ms": to_ms, "duration_ms": facts.duration_ms})));
        }
        let ffmpeg = ctx.tool_path(tools::FFMPEG)?;
        let second = |ms: u64| format!("{:.3}", ms as f64 / 1000.0);
        let mut args: Vec<String> = ["-v", "error", "-nostdin", "-y"].map(String::from).to_vec();
        let (name, mime) = if what == "clip" { ("piece.mp4", "video/mp4") } else { ("piece.jpg", "image/jpeg") };
        let path = ctx.temp_dir.join(name);
        if what == "clip" {
            args.extend(["-ss".into(), second(from_ms), "-t".into(), second(to_ms - from_ms)]);
            args.extend(input_args(&input));
            args.extend(["-map".into(), "0:v:0".into()]);
            if keep_sound && facts.audio {
                args.extend(["-map", "0:a:0", "-c:a", "aac", "-b:a", "128k"].map(String::from));
            } else {
                args.push("-an".into());
            }
            args.extend(["-vf".into(), scale_filter(1920), "-c:v".into(), "libx264".into(), "-preset".into(), "fast".into(), "-crf".into(), "18".into(), "-pix_fmt".into(), "yuv420p".into(), "-movflags".into(), "+faststart".into()]);
        } else {
            let at = if what == "first_frame" { from_ms } else { to_ms.saturating_sub(60).max(from_ms) };
            args.extend(["-ss".into(), second(at)]);
            args.extend(input_args(&input));
            args.extend(["-map".into(), "0:v:0".into(), "-frames:v".into(), "1".into(), "-vf".into(), scale_filter(1920), "-q:v".into(), "2".into()]);
        }
        args.extend(["-sn", "-dn", "-map_metadata", "-1", "-map_chapters", "-1", "-fflags", "+bitexact", "-flags:v", "+bitexact"].map(String::from));
        args.push(path.to_string_lossy().into_owned());
        ctx.run_tool(&ffmpeg, &args, 64 * 1024).await?.ok()?;
        let artifact = ctx.io.put_artifact_file(&ctx.artifact_key(name), name, mime, &path).await?;
        let duration_ms = if what == "clip" { to_ms - from_ms } else { 0 };
        Ok(NativeOutcome::new(json!({"duration_ms": duration_ms, "media": media_facts(&facts), "obj_id": artifact.obj_id, "mime": mime, "bytes": artifact.size}))
            .with_artifacts(vec![artifact.obj_id]))
    }
}
