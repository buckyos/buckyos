//! `--detail`: a video looked at from the original again, closer than a model or the conversion looks on its own
//! (notepads/smart-video-editing-todo.md B2). `media.shots` takes the stills — over the whole length and where picture or
//! sound change, or close together over a stretch — each with its real time in ms; `media.speech` gives what is said there.
//! A run is asked for by the detail and the stretch, so a survey never answers for a close look, and the same look again
//! comes from the kept steps.

use std::sync::Arc;

use buckyos_api::media_fit::{self, limit_keys, FolderWeight, MediaKind, ModelMediaProfile, AICC_DEFAULT_MAX_RESOURCES, CONTEXT_SHARE_PERCENT, IMAGE_TOKENS};
use buckyos_api::{AiContent, AiMessage};
use llm_context::LlmClient;
use serde_json::{json, Value};

use super::flow::{infer, named_object, run_workflow, Decision, Model, Prepared, WorkflowFailure};
use super::pipeline::{format_time, progress, PipelineTrace};
use super::{build_error_result, ResolvedMedia, RunOpts, CLI_EXIT_ERROR, CLI_EXIT_USAGE};
use crate::AgentToolResult;

const SHOTS: &str = "media.shots";
const SPEECH: &str = "media.speech";
/// The longest video the two take (`max_duration_ms` of their definitions).
const LONGEST_MS: u64 = 14_400_000;
/// Text beside the stills, for the room left to them.
const TEXT_TOKENS: u64 = 8_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    Survey,
    Close,
}

impl Detail {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim() {
            "survey" => Ok(Detail::Survey),
            "close" => Ok(Detail::Close),
            other => Err(format!("--detail `{other}` is neither survey nor close")),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Detail::Survey => "survey",
            Detail::Close => "close",
        }
    }

    /// Interval and long edge, as the video editing takes them (frame/aiworkspace/video-edit/analysis.ts), so that both
    /// share the runs; and the most stills.
    fn sampling(self) -> (u64, u64, u64) {
        match self {
            Detail::Survey => (2_000, 512, 240),
            Detail::Close => (400, 768, 120),
        }
    }
}

/// Stills one call to the model takes.
fn room(model: &ModelMediaProfile) -> u64 {
    let images = model.limit(limit_keys::MAX_IMAGES).unwrap_or(AICC_DEFAULT_MAX_RESOURCES);
    let context = model.limit(limit_keys::MAX_CONTEXT_TOKENS).map_or(u64::MAX, |c| (c * CONTEXT_SHARE_PERCENT / 100).saturating_sub(TEXT_TOKENS) / IMAGE_TOKENS);
    images.min(context).max(1)
}

pub fn shots_input(obj_id: &str, detail: Detail, time: Option<(u64, u64)>, model: &ModelMediaProfile) -> Value {
    let (interval_ms, edge, most) = detail.sampling();
    let mut input = json!({"obj_id": obj_id, "mode": "survey", "interval_ms": interval_ms, "max_frames": most.min(room(model)), "frame_max_edge": edge});
    if time.is_some() || detail == Detail::Close {
        let (from, to) = time.unwrap_or((0, LONGEST_MS));
        input["mode"] = json!("windows");
        input["windows"] = json!([{"from_ms": from, "to_ms": to}]);
    }
    input
}

fn speech_input(obj_id: &str, time: Option<(u64, u64)>, timestamps: &str) -> Value {
    let mut input = json!({"obj_id": obj_id, "timestamps": timestamps});
    if let Some((from, to)) = time {
        input["windows"] = json!([{"from_ms": from, "to_ms": to}]);
    }
    input
}

/// What is said in the stretch; `Err` says why nobody knows.
async fn hear(obj_id: &str, time: Option<(u64, u64)>, session: Option<&str>) -> Result<(Value, PipelineTrace), WorkflowFailure> {
    // a recogniser that gives no times of its own refuses to be asked for them
    let mut last = None;
    for timestamps in ["segment", "none"] {
        match run_workflow(SPEECH, obj_id, speech_input(obj_id, time, timestamps), session, None).await {
            Ok((output, trace)) => {
                let heard = ["heard", "silent"].iter().find_map(|n| output.get(*n).filter(|v| !v.is_null())).cloned();
                return Ok((heard.unwrap_or(Value::Null), trace));
            }
            Err(failure) => last = Some(failure),
        }
    }
    Err(last.expect("two attempts"))
}

fn spans(value: &Value) -> Vec<(u64, u64)> {
    value.as_array().into_iter().flatten().filter_map(|w| Some((w["from_ms"].as_u64()?, w["to_ms"].as_u64()?))).collect()
}

fn list(windows: &[(u64, u64)]) -> String {
    windows.iter().map(|(a, b)| format!("{}-{}", format_time(*a), format_time(*b))).collect::<Vec<_>>().join(", ")
}

/// Built from the outputs of the two runs: the model's input, its weight, notes for the calling Agent, and `reading`.
pub fn stills_content(name: Option<&str>, detail: Detail, shots: &Value, speech: Result<&Value, &str>) -> Result<(Vec<AiContent>, FolderWeight, Vec<String>, String), String> {
    let frames = shots["frames"].as_array().filter(|f| !f.is_empty()).ok_or("no still could be taken of this video")?;
    let (covered, gaps) = (spans(&shots["covered"]), spans(&shots["gaps"]));
    let duration = shots["media"]["duration_ms"].as_u64().unwrap_or(0);
    let named = name.map(|n| format!(" \u{ab}{n}\u{bb}")).unwrap_or_default();
    let mut weight = FolderWeight::default();
    let mut notes = Vec::new();
    let mut text = format!(
        "Stills of a video{named} ({} long), taken from the original over {}: {} of them, each after a line with its time (minutes:seconds). {} Whatever happens between two stills was not seen; say so where it matters.",
        format_time(duration),
        list(&covered),
        frames.len(),
        match detail {
            Detail::Survey => "They are spread over the time, with more where picture or sound change.",
            Detail::Close => "They follow each other closely.",
        },
    );
    if !gaps.is_empty() {
        text.push_str(&format!(" Not looked at: {}.", list(&gaps)));
        notes.push(format!("Note: only {} was looked at, as much as one call takes; ask again with --time for {}.", list(&covered), list(&gaps)));
    }
    let said = match speech {
        Ok(v) if v["status"] == "absent" => "The video has no sound.".to_string(),
        Ok(v) if v["status"] == "ok" => {
            let mut lines = "What is said there, by speech recognition (words may be misheard; it says nothing of tone, music or other sounds):".to_string();
            for line in v["lines"].as_array().into_iter().flatten() {
                let (from, to) = (line["start_ms"].as_u64().unwrap_or(0), line["end_ms"].as_u64().unwrap_or(0));
                lines.push_str(&format!("\n[{}-{}] {}", format_time(from), format_time(to), line["text"].as_str().unwrap_or("").trim()));
            }
            lines
        }
        Ok(_) => "There is sound, but no speech was recognized in it.".to_string(),
        Err(why) => {
            notes.push(format!("Note: the sound was not examined ({why}); this answer comes from the pictures alone."));
            "The sound could not be examined: do not say anything about it.".to_string()
        }
    };
    weight.text_bytes = (text.len() + said.len()) as u64;
    let mut content = vec![AiContent::text(text), AiContent::text(said)];
    for frame in frames {
        let (at, id) = (frame["time_ms"].as_u64().unwrap_or(0), frame["image_obj_id"].as_str().ok_or("a still has no picture")?);
        let (w, h) = (frame["width"].as_u64().unwrap_or(0), frame["height"].as_u64().unwrap_or(0));
        weight.images += 1;
        weight.max_long_edge = weight.max_long_edge.max(w.max(h));
        weight.max_pixels = weight.max_pixels.max(w * h);
        content.push(AiContent::text(format!("Still at {}:", format_time(at))));
        content.push(AiContent::image(named_object(id)?));
    }
    let reading = format!("{} stills of{named}, {}", frames.len(), list(&covered));
    Ok((content, weight, notes, reading))
}

/// The whole call for `--detail`.
pub async fn look(opts: &RunOpts, media: &ResolvedMedia, detail: Detail, model: &Model, history: &[AiMessage], llm: &Arc<dyn LlmClient>) -> (AgentToolResult, i32) {
    if MediaKind::of_mime(&media.mime) != MediaKind::Video || !opts.pages.is_empty() {
        return (build_error_result(opts, format!("--detail is for a video, with --time for a stretch of it; this is {}", media.mime)), CLI_EXIT_USAGE);
    }
    let decision = |kind, reason: String| Decision { kind, not_direct: None, reason, model: model.label(), workflow: Some(SHOTS.to_string()), obj_id: media.object_id(), mime: media.mime.clone() };
    let failed = |message: String, trace: Option<PipelineTrace>| {
        let mut result = build_error_result(opts, message);
        super::attach_details(&mut result, &decision("failed", format!("--detail {}", detail.label())), trace.as_ref(), None, None);
        (result, CLI_EXIT_ERROR)
    };
    let obj_id = match media.frozen_id().await {
        Ok(id) => id.to_string(),
        Err(err) => return failed(err, None),
    };
    progress(format!("taking stills of the original ({}{})", detail.label(), opts.time.map(|t| format!(", {}", list(&[t]))).unwrap_or_default()));
    let session = opts.session_id.as_deref();
    let (shots, speech) = tokio::join!(run_workflow(SHOTS, &obj_id, shots_input(&obj_id, detail, opts.time, &model.profile), session, None), hear(&obj_id, opts.time, session));
    let (output, mut trace) = match shots {
        Ok(done) => done,
        Err(failure) => return failed(failure.message, failure.trace),
    };
    let speech = speech.map(|(heard, more)| {
        trace.more_runs.push(more);
        heard
    });
    let shots = output.get("frames").cloned().unwrap_or(Value::Null);
    let built = stills_content(media.name.as_deref(), detail, &shots, speech.as_ref().map_err(|f| f.message.as_str()));
    let (content, weight, notes, reading) = match built {
        Ok(built) => built,
        Err(err) => return failed(err, Some(trace)),
    };
    if let Err(why) = media_fit::folder_verdict(&weight, &model.profile) {
        return failed(format!("{reading} do not fit {} in one call ({why}); ask for a shorter stretch with --time", model.label()), Some(trace));
    }
    let preprocess = json!({"detail": detail.label(), "covered": shots["covered"], "gaps": shots["gaps"], "stills": weight.images});
    let mut d = decision("stills", format!("--detail {}", detail.label()));
    d.obj_id = Some(obj_id);
    let prepared = Prepared { content, decision: d, trace: Some(trace), preprocess: Some(preprocess), folder: None, notes, reading };
    infer(opts, history, llm, model, &media.mime, &media.label(), prepared).await
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMG: &str = "cyfile:d05ec9f1d9ff3713fda374c2ad1e1a9ff1b168c941772df29769935fbbb49fdd";
    const IMG2: &str = "cyfile:e05ec9f1d9ff3713fda374c2ad1e1a9ff1b168c941772df29769935fbbb49fdd";

    fn model(limits: &[(&str, u64)]) -> ModelMediaProfile {
        ModelMediaProfile { exact_model: "m@p".into(), limits: limits.iter().map(|(k, v)| (k.to_string(), *v)).collect(), ..Default::default() }
    }

    #[test]
    fn what_is_asked_for_is_part_of_the_run() {
        let many = model(&[(limit_keys::MAX_IMAGES, 600), (limit_keys::MAX_CONTEXT_TOKENS, 1_000_000)]);
        let survey = shots_input("cyfile:a", Detail::Survey, None, &many);
        assert_eq!((&survey["mode"], &survey["max_frames"], survey.get("windows")), (&json!("survey"), &json!(240), None));
        let close = shots_input("cyfile:a", Detail::Close, Some((8_100, 8_900)), &many);
        assert_eq!((&close["mode"], &close["interval_ms"], &close["windows"]), (&json!("windows"), &json!(400), &json!([{"from_ms": 8_100, "to_ms": 8_900}])));
        let key = |input: &Value| super::super::pipeline::RunLedger::request_key(SHOTS, "cyfile:a", input);
        assert_ne!(key(&survey), key(&close));
        assert_ne!(key(&close), key(&shots_input("cyfile:a", Detail::Close, Some((8_100, 9_000)), &many)));
        assert_ne!(key(&survey), key(&shots_input("cyfile:a", Detail::Survey, Some((0, 9_000)), &many)));
        // no more stills than one call to the model takes
        assert_eq!(shots_input("cyfile:a", Detail::Close, None, &model(&[]))["max_frames"], 16);
        assert_eq!(shots_input("cyfile:a", Detail::Close, None, &model(&[(limit_keys::MAX_IMAGES, 600), (limit_keys::MAX_CONTEXT_TOKENS, 32_000)]))["max_frames"], 7);
        assert!(Detail::parse("deep").is_err());
    }

    #[test]
    fn two_stills_of_one_second_go_with_their_own_times() {
        let frame = |at: u64, id: &str| json!({"index": 0, "asked_ms": at, "time_ms": at, "reason": "window", "image_obj_id": id, "width": 768, "height": 432});
        let shots = json!({"frames": [frame(8_100, IMG), frame(8_600, IMG2)], "media": {"duration_ms": 60_000}, "covered": [{"from_ms": 8_000, "to_ms": 9_000}], "gaps": [{"from_ms": 9_000, "to_ms": 12_000}]});
        let heard = json!({"status": "ok", "lines": [{"start_ms": 8_200, "end_ms": 9_000, "text": "look!"}]});
        let (content, weight, notes, reading) = stills_content(Some("a.mp4"), Detail::Close, &shots, Ok(&heard)).unwrap();
        let sent = serde_json::to_string(&content).unwrap();
        let place = |s: &str| sent.find(s).unwrap_or_else(|| panic!("{s} is not in {sent}"));
        assert!(place("Still at 00:08.100") < place(&IMG[7..]) && place(&IMG[7..]) < place("Still at 00:08.600") && place("Still at 00:08.600") < place(&IMG2[7..]));
        assert!(sent.contains("[00:08.200-00:09] look!") && sent.contains("Not looked at: 00:09-00:12."));
        assert_eq!((weight.images, weight.max_long_edge), (2, 768));
        assert!(notes[0].contains("--time for 00:09-00:12"), "{notes:?}");
        assert_eq!(reading, "2 stills of \u{ab}a.mp4\u{bb}, 00:08-00:09");
        // the pictures count without the sound, and the answer says so
        let (_, _, notes, _) = stills_content(None, Detail::Close, &shots, Err("no speech recognition")).unwrap();
        assert!(notes[1].contains("no speech recognition"));
        assert!(stills_content(None, Detail::Survey, &json!({"frames": []}), Ok(&heard)).is_err());
    }
}
