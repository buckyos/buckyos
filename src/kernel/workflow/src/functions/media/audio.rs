//! Recordings in the `media.understand` entry definition (notepads/
//! llm-understand-media-upgrade-todo.md U6): `media.split_audio` cuts a sound
//! track into segments speech recognition takes, `media.transcode_audio`
//! rewrites a recording into a format a listening model takes, and
//! `media.transcript` joins what `service::aicc.audio.asr` heard in each
//! segment into a timed transcript, judging whether it fits the model as one
//! file or becomes a folder.

use super::video::{ffprobe, input_args};
use super::{function, resource_limit, tool_output_error, tools, SPLIT_AUDIO, TRANSCODE_AUDIO, TRANSCRIPT, UNSUPPORTED_MEDIA};
use crate::native::{param_str, param_u64, ExecutionLane, NativeContext, NativeFunction, NativeOutcome};
use async_trait::async_trait;
use buckyos_api::media_fit::{direct_verdict, MediaFacts, ModelMediaProfile};
use buckyos_api::{error_codes, FunctionObject, ThunkExecutionError};
use serde_json::{json, Value};

/// Most segments one recording is cut into: the `for_each` that transcribes
/// them allows as many.
pub const MAX_SEGMENTS: usize = 1000;
/// What a segment is encoded as for speech recognition: mono 16 kHz MP3, which
/// every ASR Provider takes and keeps a minute under 400 KB.
pub const SEGMENT_MIME: &str = "audio/mpeg";

// ---------- media.split_audio ----------

pub fn split_audio_function_object() -> FunctionObject {
    function(
        SPLIT_AUDIO,
        true,
        &["content_id"],
        json!({
            "type": "object",
            "required": ["content_id", "segment_ms", "max_duration_ms"],
            "additionalProperties": false,
            "properties": {
                "content_id": {"type": "string"},
                "segment_ms": {"type": "integer", "minimum": 5000},
                "max_duration_ms": {"type": "integer", "minimum": 1}
            }
        }),
        "media.audio_segments",
        split_audio_result_schema(),
    )
}

pub fn split_audio_result_schema() -> Value {
    json!({
        "type": "object",
        "required": ["status", "duration_ms", "segments", "asr_items"],
        "properties": {
            "status": {"type": "string", "enum": ["ok", "absent"]},
            "duration_ms": {"type": "integer"},
            "codec": {"type": "string"},
            "segments": {"type": "array", "items": {
                "type": "object",
                "required": ["index", "start_ms", "end_ms", "audio_obj_id"],
                "properties": {
                    "index": {"type": "integer"},
                    "start_ms": {"type": "integer"},
                    "end_ms": {"type": "integer"},
                    "audio_obj_id": {"type": "string"},
                    "bytes": {"type": "integer"}
                }
            }},
            "asr_items": {"type": "array", "items": {
                "type": "object",
                "required": ["audio"],
                "properties": {"audio": {"type": "object"}}
            }}
        }
    })
}

/// `(file name, start_ms, end_ms)` of each line of ffmpeg's segment list (csv).
pub fn parse_segment_list(text: &str) -> Vec<(String, u64, u64)> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.trim().rsplitn(3, ',');
            let end = fields.next()?.trim().parse::<f64>().ok()?;
            let start = fields.next()?.trim().parse::<f64>().ok()?;
            let name = fields.next()?.trim().trim_matches('"').to_string();
            let ms = |s: f64| (s * 1000.0).round().max(0.0) as u64;
            Some((name, ms(start), ms(end).max(ms(start))))
        })
        .collect()
}

pub struct SplitAudio;

impl SplitAudio {
    pub const TOOLS: &'static [&'static str] = &[tools::FFPROBE, tools::FFMPEG];
}

#[async_trait]
impl NativeFunction for SplitAudio {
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
        let input = ctx.open_tool_input(content_id, "input.media").await?;
        let info = ffprobe(ctx, &input).await?;
        let Some(codec) = info.audio_codec.clone() else {
            return Ok(NativeOutcome::new(json!({
                "status": "absent",
                "duration_ms": info.duration_ms,
                "segments": [],
                "asr_items": [],
            })));
        };
        let too_long = |duration_ms: u64| {
            resource_limit(
                format!("audio duration {duration_ms} ms exceeds the limit of {max_duration_ms} ms"),
                json!({"duration_ms": duration_ms, "max_duration_ms": max_duration_ms}),
            )
        };
        if info.duration_ms > max_duration_ms {
            return Err(too_long(info.duration_ms));
        }
        if info.duration_ms > 0 && info.duration_ms.div_ceil(segment_ms) as usize > MAX_SEGMENTS {
            return Err(resource_limit(
                format!("{} ms in {segment_ms} ms segments is more than {MAX_SEGMENTS} segments", info.duration_ms),
                json!({"duration_ms": info.duration_ms, "segment_ms": segment_ms, "max_segments": MAX_SEGMENTS}),
            ));
        }
        let dir = ctx.temp_dir.join("segments");
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|err| ThunkExecutionError::new(error_codes::INTERNAL, format!("create {}: {err}", dir.display())))?;
        let list = dir.join("list.csv");
        let ffmpeg = ctx.tool_path(tools::FFMPEG)?;
        let mut args = vec!["-v".to_string(), "error".to_string(), "-y".to_string()];
        args.extend(input_args(&input));
        args.extend(
            [
                "-map", "0:a:0", "-vn", "-sn", "-dn", "-ac", "1", "-ar", "16000", "-c:a", "libmp3lame", "-b:a", "48k",
                "-map_metadata", "-1", "-flags:a", "+bitexact", "-f", "segment",
                "-segment_format", "mp3", "-segment_format_options", "id3v2_version=0:write_xing=0",
                "-reset_timestamps", "1", "-segment_list_type", "csv",
            ]
            .map(String::from),
        );
        args.extend([
            "-segment_time".to_string(),
            format!("{:.3}", segment_ms as f64 / 1000.0),
            "-segment_list".to_string(),
            list.to_string_lossy().into_owned(),
            dir.join("seg-%04d.mp3").to_string_lossy().into_owned(),
        ]);
        let out = ctx.run_tool(&ffmpeg, &args, 64 * 1024).await?;
        if !out.success {
            return Err(tool_output_error(&out, "splitting the audio track failed"));
        }
        let listed = tokio::fs::read_to_string(&list)
            .await
            .map_err(|_| tool_output_error(&out, "splitting the audio track wrote no segment list"))?;
        let parsed = parse_segment_list(&listed);
        if parsed.is_empty() {
            return Err(tool_output_error(&out, "splitting the audio track produced no segment"));
        }
        if parsed.len() > MAX_SEGMENTS {
            return Err(resource_limit(
                format!("the recording is more than {MAX_SEGMENTS} segments of {segment_ms} ms"),
                json!({"segments": parsed.len(), "max_segments": MAX_SEGMENTS}),
            ));
        }
        let duration_ms = if info.duration_ms > 0 { info.duration_ms } else { parsed.last().map(|(_, _, end)| *end).unwrap_or(0) };
        if duration_ms > max_duration_ms {
            return Err(too_long(duration_ms));
        }
        let mut segments = Vec::new();
        let mut items = Vec::new();
        let mut refs = Vec::new();
        for (i, (file, start_ms, end_ms)) in parsed.into_iter().enumerate() {
            ctx.check_cancelled()?;
            let index = i + 1;
            let path = dir.join(&file);
            let name = format!("segment-{index:04}.mp3");
            let artifact = ctx
                .io
                .put_artifact_file(&ctx.artifact_key(&format!("segments/{index:04}.mp3")), &name, SEGMENT_MIME, &path)
                .await?;
            let _ = tokio::fs::remove_file(&path).await;
            segments.push(json!({
                "index": index,
                "start_ms": start_ms,
                "end_ms": end_ms,
                "audio_obj_id": artifact.obj_id,
                "bytes": artifact.size,
            }));
            items.push(json!({"audio": {"kind": "named_object", "obj_id": artifact.obj_id}}));
            refs.push(artifact.obj_id);
        }
        Ok(NativeOutcome::new(json!({
            "status": "ok",
            "duration_ms": duration_ms,
            "codec": codec,
            "segments": segments,
            "asr_items": items,
        }))
        .with_artifacts(refs))
    }
}

// ---------- media.transcode_audio ----------

pub const TRANSCODE_FORMATS: [&str; 4] = ["mp3", "m4a", "wav", "flac"];

pub fn transcode_audio_function_object() -> FunctionObject {
    function(
        TRANSCODE_AUDIO,
        true,
        &["content_id"],
        json!({
            "type": "object",
            "required": ["content_id", "format", "max_duration_ms"],
            "additionalProperties": false,
            "properties": {
                "content_id": {"type": "string"},
                "format": {"type": "string", "enum": TRANSCODE_FORMATS},
                "max_duration_ms": {"type": "integer", "minimum": 1}
            }
        }),
        "media.transcoded_audio",
        transcode_audio_result_schema(),
    )
}

pub fn transcode_audio_result_schema() -> Value {
    json!({
        "type": "object",
        "required": ["audio_obj_id", "mime", "bytes", "duration_ms"],
        "properties": {
            "audio_obj_id": {"type": "string"},
            "mime": {"type": "string"},
            "bytes": {"type": "integer"},
            "duration_ms": {"type": "integer"}
        }
    })
}

/// `(mime, ffmpeg output arguments)` of a transcode target.
pub fn transcode_args(format: &str) -> Option<(&'static str, &'static [&'static str])> {
    Some(match format {
        "mp3" => ("audio/mpeg", &["-c:a", "libmp3lame", "-b:a", "128k", "-f", "mp3"]),
        "m4a" => ("audio/mp4", &["-c:a", "aac", "-b:a", "128k", "-movflags", "+faststart", "-f", "ipod"]),
        "wav" => ("audio/wav", &["-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le", "-f", "wav"]),
        "flac" => ("audio/flac", &["-c:a", "flac", "-f", "flac"]),
        _ => return None,
    })
}

pub struct TranscodeAudio;

impl TranscodeAudio {
    pub const TOOLS: &'static [&'static str] = &[tools::FFPROBE, tools::FFMPEG];
}

#[async_trait]
impl NativeFunction for TranscodeAudio {
    fn tools(&self) -> &'static [&'static str] {
        Self::TOOLS
    }

    fn lane(&self) -> ExecutionLane {
        ExecutionLane::Video
    }

    async fn invoke(&self, ctx: &NativeContext, params: &Value) -> Result<NativeOutcome, ThunkExecutionError> {
        ctx.require_tools(Self::TOOLS)?;
        let content_id = param_str(params, "content_id")?;
        let format = param_str(params, "format")?;
        let max_duration_ms = param_u64(params, "max_duration_ms")?;
        let (mime, format_args) =
            transcode_args(format).ok_or_else(|| crate::native::invalid_params(format!("unknown audio format `{format}`")))?;
        let input = ctx.open_tool_input(content_id, "input.media").await?;
        let info = ffprobe(ctx, &input).await?;
        if info.audio_codec.is_none() {
            return Err(ThunkExecutionError::new(UNSUPPORTED_MEDIA, "the recording has no audio stream"));
        }
        if info.duration_ms > max_duration_ms {
            return Err(resource_limit(
                format!("audio duration {} ms exceeds the limit of {max_duration_ms} ms", info.duration_ms),
                json!({"duration_ms": info.duration_ms, "max_duration_ms": max_duration_ms}),
            ));
        }
        let file = format!("audio.{format}");
        let output = ctx.temp_dir.join(&file);
        let ffmpeg = ctx.tool_path(tools::FFMPEG)?;
        let mut args = vec!["-v".to_string(), "error".to_string(), "-y".to_string()];
        args.extend(input_args(&input));
        args.extend(["-map", "0:a:0", "-vn", "-sn", "-dn", "-map_metadata", "-1", "-flags:a", "+bitexact"].map(String::from));
        args.extend(format_args.iter().map(|a| a.to_string()));
        args.push(output.to_string_lossy().into_owned());
        ctx.run_tool(&ffmpeg, &args, 64 * 1024).await?.ok()?;
        let artifact = ctx.io.put_artifact_file(&ctx.artifact_key(&file), &file, mime, &output).await?;
        Ok(NativeOutcome::new(json!({
            "audio_obj_id": artifact.obj_id,
            "mime": mime,
            "bytes": artifact.size,
            "duration_ms": info.duration_ms,
        }))
        .with_artifacts(vec![artifact.obj_id]))
    }
}

// ---------- media.transcript ----------

pub const TRANSCRIPT_MIME: &str = "text/plain";
const NO_SPEECH: &str = "(no speech recognized)";
const NO_AUDIO: &str = "(no audio track)";

pub fn transcript_function_object() -> FunctionObject {
    function(
        TRANSCRIPT,
        true,
        &[],
        json!({
            "type": "object",
            "required": ["family", "split", "asr", "model", "reason"],
            "additionalProperties": false,
            "properties": {
                "family": {"type": "string", "enum": ["audio", "video"]},
                "split": {"type": "object"},
                "asr": {"type": "array"},
                "model": {"type": "object"},
                "reason": {"type": "string"}
            }
        }),
        "media.transcript",
        transcript_result_schema(),
    )
}

pub fn transcript_result_schema() -> Value {
    json!({
        "type": "object",
        "required": ["status", "path", "reason", "transcript_obj_id", "bytes", "duration_ms", "segments"],
        "properties": {
            "status": {"type": "string", "enum": ["ok", "no_text", "absent"]},
            "path": {"type": "string", "enum": ["file", "folder", "video"]},
            "reason": {"type": "string"},
            "transcript_obj_id": {"type": "string"},
            "bytes": {"type": "integer"},
            "duration_ms": {"type": "integer"},
            "segments": {"type": "array", "items": {
                "type": "object",
                "required": ["index", "start_ms", "end_ms", "status"],
                "properties": {
                    "index": {"type": "integer"},
                    "start_ms": {"type": "integer"},
                    "end_ms": {"type": "integer"},
                    "status": {"type": "string", "enum": ["ok", "no_text", "absent"]},
                    "text_obj_id": {"type": "string"},
                    "audio_obj_id": {"type": "string"},
                    "chars": {"type": "integer"}
                }
            }}
        }
    })
}

/// `mm:ss`, or `h:mm:ss` from an hour on.
pub fn timestamp(ms: u64) -> String {
    let seconds = ms / 1000;
    if seconds >= 3600 {
        format!("{}:{:02}:{:02}", seconds / 3600, seconds % 3600 / 60, seconds % 60)
    } else {
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    }
}

/// One phrase speech recognition heard, on the recording's own time line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phrase {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The phrases of one segment `[start_ms, end_ms)` from an `audio.asr` result:
/// its timed segments when it has them (times are from the segment's start),
/// else its whole text as one phrase.
pub fn segment_phrases(asr: &Value, start_ms: u64, end_ms: u64) -> Vec<Phrase> {
    let clamp = |seconds: f64| (start_ms + (seconds.max(0.0) * 1000.0).round() as u64).min(end_ms);
    let timed: Vec<Phrase> = asr
        .get("segments")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let text = one_line(s.get("text").and_then(Value::as_str).unwrap_or(""));
            if text.is_empty() {
                return None;
            }
            let start = clamp(s.get("start_seconds").and_then(Value::as_f64).unwrap_or(0.0));
            let end = clamp(s.get("end_seconds").and_then(Value::as_f64).unwrap_or(0.0)).max(start);
            Some(Phrase { start_ms: start, end_ms: end, text })
        })
        .collect();
    if !timed.is_empty() {
        return timed;
    }
    let text = one_line(asr.get("text").and_then(Value::as_str).unwrap_or(""));
    if text.is_empty() {
        Vec::new()
    } else {
        vec![Phrase { start_ms, end_ms, text }]
    }
}

/// A transcript line: `[mm:ss-mm:ss] text`.
pub fn transcript_line(start_ms: u64, end_ms: u64, text: &str) -> String {
    format!("[{}-{}] {text}", timestamp(start_ms), timestamp(end_ms))
}

/// A segment file line: `[mm:ss] text`.
pub fn segment_line(phrase: &Phrase) -> String {
    format!("[{}] {}", timestamp(phrase.start_ms), phrase.text)
}

pub struct SegmentText {
    pub index: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub audio_obj_id: Option<String>,
    pub phrases: Vec<Phrase>,
}

/// Pairs the split segments with the ASR results, in order.
pub fn segment_texts(split: &Value, asr: &[Value]) -> Result<Vec<SegmentText>, ThunkExecutionError> {
    let segments = split.get("segments").and_then(Value::as_array).cloned().unwrap_or_default();
    if segments.len() != asr.len() {
        return Err(crate::native::invalid_params(format!(
            "{} segments but {} speech recognition results",
            segments.len(),
            asr.len()
        )));
    }
    Ok(segments
        .iter()
        .zip(asr)
        .enumerate()
        .map(|(i, (segment, heard))| {
            let start_ms = segment.get("start_ms").and_then(Value::as_u64).unwrap_or(0);
            let end_ms = segment.get("end_ms").and_then(Value::as_u64).unwrap_or(start_ms).max(start_ms);
            SegmentText {
                index: segment.get("index").and_then(Value::as_u64).unwrap_or(i as u64 + 1),
                start_ms,
                end_ms,
                audio_obj_id: segment.get("audio_obj_id").and_then(Value::as_str).map(str::to_string),
                phrases: segment_phrases(heard, start_ms, end_ms),
            }
        })
        .collect())
}

/// The whole transcript: every phrase on a line, and a line saying so for a
/// segment where nothing was heard.
pub fn transcript_text(segments: &[SegmentText]) -> String {
    let mut out = String::new();
    for segment in segments {
        if segment.phrases.is_empty() {
            out.push_str(&transcript_line(segment.start_ms, segment.end_ms, NO_SPEECH));
            out.push('\n');
        }
        for phrase in &segment.phrases {
            out.push_str(&transcript_line(phrase.start_ms, phrase.end_ms, &phrase.text));
            out.push('\n');
        }
    }
    out
}

/// `file` when the transcript fits the model as one text, else `folder`.
pub fn transcript_fit(bytes: u64, model: &ModelMediaProfile) -> Result<String, String> {
    direct_verdict(&MediaFacts::new(TRANSCRIPT_MIME, bytes), model)
}

pub struct Transcript;

#[async_trait]
impl NativeFunction for Transcript {
    fn lane(&self) -> ExecutionLane {
        ExecutionLane::Light
    }

    async fn invoke(&self, ctx: &NativeContext, params: &Value) -> Result<NativeOutcome, ThunkExecutionError> {
        let family = param_str(params, "family")?;
        let plan_reason = param_str(params, "reason")?;
        let split = params.get("split").cloned().unwrap_or(Value::Null);
        let asr = params.get("asr").and_then(Value::as_array).cloned().unwrap_or_default();
        let model: ModelMediaProfile = serde_json::from_value(params.get("model").cloned().unwrap_or(Value::Null))
            .map_err(|err| crate::native::invalid_params(format!("param `model` is not a model profile: {err}")))?;
        let duration_ms = split.get("duration_ms").and_then(Value::as_u64).unwrap_or(0);
        let absent = split.get("status").and_then(Value::as_str) == Some("absent");
        if absent && family == "audio" {
            return Err(ThunkExecutionError::new(UNSUPPORTED_MEDIA, "the recording has no audio stream"));
        }
        let texts = segment_texts(&split, &asr)?;
        let mut refs = Vec::new();
        let mut entries = Vec::new();
        for segment in &texts {
            let mut entry = json!({
                "index": segment.index,
                "start_ms": segment.start_ms,
                "end_ms": segment.end_ms,
                "status": if segment.phrases.is_empty() { "no_text" } else { "ok" },
            });
            if let Some(audio) = &segment.audio_obj_id {
                entry["audio_obj_id"] = json!(audio);
                refs.push(audio.clone());
            }
            if !segment.phrases.is_empty() {
                let body: String = segment.phrases.iter().map(|p| segment_line(p) + "\n").collect();
                entry["chars"] = json!(body.chars().count());
                let name = format!("segment-{:04}.txt", segment.index);
                let artifact = ctx
                    .io
                    .put_artifact(&ctx.artifact_key(&format!("segments/{:04}.txt", segment.index)), &name, TRANSCRIPT_MIME, body.into_bytes())
                    .await?;
                entry["text_obj_id"] = json!(artifact.obj_id);
                refs.push(artifact.obj_id);
            }
            entries.push(entry);
        }
        let text = if absent { transcript_line(0, duration_ms, NO_AUDIO) + "\n" } else { transcript_text(&texts) };
        let bytes = text.len() as u64;
        let heard = texts.iter().any(|s| !s.phrases.is_empty());
        let status = if absent { "absent" } else if heard { "ok" } else { "no_text" };
        let artifact = ctx
            .io
            .put_artifact(&ctx.artifact_key("transcript.txt"), "transcript.txt", TRANSCRIPT_MIME, text.into_bytes())
            .await?;
        refs.push(artifact.obj_id.clone());
        let (path, reason) = match family {
            "video" => ("video", plan_reason.to_string()),
            _ => match transcript_fit(bytes, &model) {
                Ok(_) => ("file", format!("{plan_reason}; the transcript ({bytes} bytes) fits the model's context")),
                Err(why) => ("folder", format!("{plan_reason}; the transcript does not fit as one text ({why}): a folder by segment")),
            },
        };
        Ok(NativeOutcome::new(json!({
            "status": status,
            "path": path,
            "reason": reason,
            "transcript_obj_id": artifact.obj_id,
            "bytes": bytes,
            "duration_ms": duration_ms,
            "segments": entries,
        }))
        .with_artifacts(refs))
    }
}
