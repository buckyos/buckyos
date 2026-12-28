//! Reading a folder too large for one request (notepads/
//! llm-understand-media-upgrade-todo.md §3.4, U10): the same xllm Run as one
//! inference, with its tools on. It looks through the folder with read-only
//! `exec` and `read_file`, and runs `llm_understand_media` on a page image or
//! a frame when it needs to see one; that call is one level down (depth 2)
//! and takes only files of this folder.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use buckyos_api::{AiContent, AiMessage, AiRole};
use llm_context::LlmClient;

use super::catalog::{CatalogFile, TRANSCRIPT_FILE};
use super::flow::{self, Decision, Model, CALLS_ENV, DEPTH_ENV, FOLDER_ENV, MAX_NESTED_CALLS};
use super::pipeline::{progress, PipelineTrace};
use super::{
    build_error_result, build_outcome_result, report_rules, AgentToolResult, RunOpts, CLI_EXIT_ERROR,
};
use crate::xllm::{LoopModel, TaskInput, TaskOverrides, XllmDeps, XllmRun, XllmTask};

/// Tool rounds of one reading, as `llm_explore`.
pub const MAX_TOOL_ROUNDS: u32 = 16;
const README_CHARS: usize = 6_000;

fn loop_prompt(file: &CatalogFile) -> String {
    let parts = if file.is_timeline() {
        format!(
            "- `README.md` says what the folder holds; `index.tsv` has one row a segment: segment, start, end, status, frames, speech (its first words).\n\
             - `{TRANSCRIPT_FILE}` is all the speech, one `[mm:ss-mm:ss] text` line a phrase; `segments/0001.txt` is one segment's.\n\
             - `frames/0001-00m12s.jpg` is a frame: its number and the time it shows (videos only).\n\
             The speech is speech recognition: it does not tell tone, music or other sounds, and words may be misheard."
        )
    } else {
        "- `README.md` says what the folder holds; `index.tsv` has one row a page: page, status, text_source (layer | ocr | -), chars, image_wh, first_line.\n\
         - `pages/0001.txt` is the text of page 1 (OCR where marked; it may contain recognition errors); `pages/0001.png` its image."
            .to_string()
    };
    format!(
        "You are OpenDAN's media-understanding side context, reading a converted document, video or recording that is too large to be read in one request. \
         It is a folder; your working directory is that folder.\n\n\
         The folder:\n{parts}\n\n\
         How to work:\n\
         - Use `exec` with ls, grep, head, sed -n, wc only, and `read_file`, to find the pages or the stretch the goal is about. Never write, move or delete anything.\n\
         - To see a page image or a frame (a figure, a table, handwriting, what is on screen), run `llm_understand_media <path in this folder> --goal \"<what to look for>\"` with `exec`. It answers with observations; it takes only files of this folder, and at most {MAX_NESTED_CALLS} calls in all.\n\
         - Search first, then read what matters. Do not read everything when the goal is about a part.\n\
         - Name where each observation comes from: a page (\"page 12\") or a time (\"00:01:05\").\n\
         - Do not say you have seen a part you have not read or looked at. When tool calls run out, or the answer may be in parts you did not read, say which parts you read and which you did not.\n\n\
         When you are done, answer with the report and nothing else: one JSON object with exactly these fields:\n{}",
        report_rules()
    )
}

/// The context of the reading, beside the goal: the README, cut.
fn first_message(dir: &Path, goal: &str) -> String {
    let readme = std::fs::read_to_string(dir.join("README.md")).unwrap_or_default();
    let readme: String = readme.chars().take(README_CHARS).collect();
    format!("Folder: {}\n\nREADME.md:\n{readme}\n\nGoal: {goal}", dir.display())
}

/// `<work_dir>/bin/llm_understand_media` running this program, for a reading
/// started where the command is not on PATH (outside a Session). The shell
/// lends every command this process's session as an AppClient token; one
/// that signed in with the device key (no token given) is a kernel service,
/// so the nested call signs in the same way instead.
#[cfg(unix)]
fn command_shim(work_dir: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let exe = std::env::current_exe().ok()?;
    let name = exe.file_name()?.to_string_lossy().into_owned();
    if !name.starts_with("agent_tool") {
        return None;
    }
    let bin = work_dir.join("bin");
    std::fs::create_dir_all(&bin).ok()?;
    let shim = bin.join("llm_understand_media");
    let quoted = exe.display().to_string().replace('\'', "'\\''");
    let given = std::env::var(crate::BUCKYOS_APPCLIENT_SESSION_TOKEN_ENV).is_ok_and(|t| !t.trim().is_empty());
    let unset = if given { String::new() } else { format!("unset {}\n", crate::BUCKYOS_APPCLIENT_SESSION_TOKEN_ENV) };
    std::fs::write(&shim, format!("#!/bin/sh\n{unset}exec '{quoted}' llm_understand_media \"$@\"\n")).ok()?;
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).ok()?;
    Some(bin)
}

#[cfg(not(unix))]
fn command_shim(_work_dir: &Path) -> Option<PathBuf> {
    None
}

#[allow(clippy::too_many_arguments)]
pub async fn run(
    opts: &RunOpts,
    history: &[AiMessage],
    llm: &Arc<dyn LlmClient>,
    model: &Model,
    file: &CatalogFile,
    dir: &Path,
    decision: Decision,
    trace: Option<PipelineTrace>,
    notes: Vec<String>,
) -> (AgentToolResult, i32) {
    // Tools need a model that calls them.
    let model = flow::route(&model.alias, true).await;
    let work_dir = opts.work_dir.clone().unwrap_or_else(|| super::default_work_dir(&opts.goal));
    if let Err(err) = std::fs::create_dir_all(&work_dir) {
        return (build_error_result(opts, format!("create {}: {err}", work_dir.display())), CLI_EXIT_ERROR);
    }
    let mut input = Vec::with_capacity(history.len() + 2);
    input.push(AiMessage::text(AiRole::System, loop_prompt(file)));
    input.extend(history.iter().cloned());
    input.push(AiMessage::new(AiRole::User, vec![AiContent::text(first_message(dir, &opts.goal))]));
    let overrides = TaskOverrides {
        model: Some(model.target().to_string()),
        loop_model: Some(LoopModel::FunctionCall),
        tools: Some(true),
        max_tool_iterations: Some(MAX_TOOL_ROUNDS),
        max_tokens: Some(opts.max_completion_tokens),
        runs_dir: Some(work_dir.clone()),
        disable_capabilities: vec!["web_search".to_string()],
        ..Default::default()
    };
    let mut deps = XllmDeps::default().with_llm(llm.clone());
    deps.skip_workdir_lock = true;
    deps.runtime_env.insert(DEPTH_ENV.to_string(), "1".to_string());
    deps.runtime_env.insert(FOLDER_ENV.to_string(), dir.display().to_string());
    deps.runtime_env.insert(CALLS_ENV.to_string(), work_dir.join("nested_calls").display().to_string());
    deps.runtime_path_prefix.extend(command_shim(&work_dir));
    progress(format!(
        "{} is too large for one request; reading it with {} and tools ({MAX_TOOL_ROUNDS} rounds at most)",
        dir.display(),
        model.label()
    ));
    let task = match XllmTask::prepare(dir, TaskInput::structured(input), overrides, &deps).await {
        Ok(task) => task,
        Err(err) => return (build_error_result(opts, format!("prepare the folder reading failed: {err}")), CLI_EXIT_ERROR),
    };
    let mut run = match XllmRun::start(task, deps).await {
        Ok(run) => run,
        Err(err) => return (build_error_result(opts, format!("start the folder reading failed: {err}")), CLI_EXIT_ERROR),
    };
    let run_id = run.run_id().to_string();
    eprintln!("llm_understand_media: work_dir={} run_id={run_id}", work_dir.display());
    let (mut result, code) = match run.execute().await {
        Ok(outcome) => build_outcome_result(outcome, &file.source.mime, &work_dir, &run_id, &opts.goal, &file.source.obj_id, true),
        Err(err) => (build_error_result(opts, format!("the folder reading failed: {err}")), CLI_EXIT_ERROR),
    };
    let calls = std::fs::metadata(work_dir.join("nested_calls")).map(|m| m.len()).unwrap_or(0);
    super::attach_details(&mut result, &decision, trace.as_ref(), None, Some(dir));
    if let serde_json::Value::Object(map) = &mut result.details {
        map.insert("folder_reading".to_string(), serde_json::json!({"model": model.label(), "nested_calls": calls, "max_tool_rounds": MAX_TOOL_ROUNDS}));
    }
    super::append_notes(&mut result, &notes);
    if opts.work_dir.is_none() && result.status == crate::AgentToolStatus::Success {
        let _ = std::fs::remove_dir_all(&work_dir);
    }
    (result, code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::catalog::CatalogSource;
    use buckyos_api::MediaManifest;

    #[test]
    fn the_prompt_says_how_the_folder_is_laid_out_and_asks_for_the_report() {
        let file = |family: &str| CatalogFile {
            source: CatalogSource { obj_id: "cyfile:a".into(), name: None, mime: "video/mp4".into(), workflow: "media.understand".into(), given_as: None },
            manifest_ids: vec![],
            manifest: MediaManifest::new(family, "x"),
        };
        let video = loop_prompt(&file("video"));
        assert!(video.contains("transcript.txt") && video.contains("frames/0001-00m12s.jpg"));
        assert!(video.contains("observations") && video.contains("Do not say you have seen"));
        let pdf = loop_prompt(&file("pdf"));
        assert!(pdf.contains("pages/0001.txt") && !pdf.contains("transcript.txt"));
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("README.md"), "# a book").unwrap();
        let msg = first_message(dir.path(), "who wrote chapter 9?");
        assert!(msg.contains("# a book") && msg.ends_with("Goal: who wrote chapter 9?"));
    }
}
