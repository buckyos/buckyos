use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::runtime::files::{FileBackend, LocalFileBackend, WholeWriteMode};
use async_trait::async_trait;
use log::warn;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
#[cfg(test)]
use tokio::fs;

use crate::{
    rewrite_path_with_shell_cwd, u64_to_usize_arg, AgentToolError, CallingConventions,
    CliInvocation, ContentInput, SessionRuntimeContext, ToolCtx, TypedTool,
};

pub const TOOL_EDIT_FILE: &str = "edit_file";
pub const TOOL_WRITE_FILE: &str = "write_file";
pub const TOOL_READ_FILE: &str = "read_file";

const CMD_PARAM_PREVIEW_KEEP_CHARS: usize = 32;
const READ_FILE_PREVIEW_MAX_LINES: usize = 200;
/// What the hints and the trailer of a read may add after its lines.
const READ_FILE_PREVIEW_RESERVE_BYTES: usize = 2048;
/// Bytes the preview takes at most at the default read limit.
const READ_FILE_PREVIEW_DEFAULT_BYTES: usize =
    crate::DEFAULT_READ_TOKEN_LIMIT as usize * 4 - READ_FILE_PREVIEW_RESERVE_BYTES;
/// Key of the once hint on reading a file (or an object) part by part.
pub const READ_PAGING_HINT_KEY: &str = "read.paging";
const READ_PAGING_HINT: &str = "`range` reads any part: \"201-400\", \"201:+200\" (200 lines from 201), \"-50:$\" (the last 50). Line numbers are those of the whole text.";
/// Leading bytes looked at for a NUL (git's binary test).
const BINARY_PROBE_BYTES: usize = 8192;

pub(crate) fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(BINARY_PROBE_BYTES).any(|b| *b == 0)
}

#[derive(Clone, Debug)]
pub struct FileToolConfig {
    pub root_dir: PathBuf,
    pub backend: Arc<dyn FileBackend>,
    pub allowed_read_roots: Vec<PathBuf>,
    pub allowed_write_roots: Vec<PathBuf>,
    pub allow_create: bool,
    pub max_write_bytes: usize,
    pub max_diff_lines: usize,
    /// `$BUCKYOS_ROOT/data` when `backend` is this machine's filesystem: a file below it is the Zone file
    /// `cyfs:///<path>`, which results name so the file can be referred to from elsewhere.
    pub dfs_root: Option<PathBuf>,
}

impl FileToolConfig {
    pub fn new(root_dir: impl Into<PathBuf>) -> Self {
        let root_dir = root_dir.into();
        Self {
            allowed_read_roots: vec![root_dir.clone()],
            allowed_write_roots: vec![root_dir.clone()],
            allow_create: true,
            max_write_bytes: usize::MAX,
            max_diff_lines: usize::MAX,
            root_dir,
            backend: Arc::new(LocalFileBackend),
            dfs_root: None,
        }
    }

    /// The Zone file reference of `abs_path`, when it is one.
    pub fn cyfs_url(&self, abs_path: &Path) -> Option<String> {
        let root = self.dfs_root.as_deref()?;
        let reference = buckyos_api::persistent_object_ref(&abs_path.to_string_lossy(), root);
        reference.starts_with("cyfs://").then_some(reference)
    }

    fn ensure_create_allowed(&self, raw_path: &str) -> Result<(), AgentToolError> {
        if self.allow_create {
            return Ok(());
        }
        Err(AgentToolError::InvalidArgs(format!(
            "creating new file is not allowed by policy: {raw_path}"
        )))
    }

    /// Names the write would create (missing folders and the file) must follow
    /// the file name rules; existing files and folders keep whatever name they have.
    async fn ensure_new_names_portable(
        &self,
        raw_path: &str,
        abs_path: &Path,
    ) -> Result<(), AgentToolError> {
        for (prefix, name, rules) in crate::path_utils::unportable_names(abs_path) {
            if !self.backend.exists(&prefix).await? {
                return Err(crate::path_utils::unportable_name_error(
                    raw_path, &name, &rules,
                ));
            }
        }
        Ok(())
    }

    fn ensure_write_size_allowed(
        &self,
        raw_path: &str,
        bytes: usize,
    ) -> Result<(), AgentToolError> {
        if bytes <= self.max_write_bytes {
            return Ok(());
        }
        Err(AgentToolError::InvalidArgs(format!(
            "write exceeds policy size limit for `{raw_path}`: {bytes} > {} bytes",
            self.max_write_bytes
        )))
    }
}

#[derive(Clone, Debug)]
pub struct FileWriteAuditRecord {
    pub file_path: String,
    pub operation: String,
    pub created: bool,
    pub changed: bool,
    pub bytes_before: usize,
    pub bytes_after: usize,
    pub diff: String,
    pub diff_truncated: bool,
}

#[async_trait]
pub trait FileWriteAuditBackend: Send + Sync {
    async fn record_file_write(
        &self,
        ctx: &SessionRuntimeContext,
        args: &Json,
        record: &FileWriteAuditRecord,
    ) -> Result<(), AgentToolError>;
}

#[derive(Clone, Debug, Default)]
pub struct NoopFileWriteAudit;

#[async_trait]
impl FileWriteAuditBackend for NoopFileWriteAudit {
    async fn record_file_write(
        &self,
        _ctx: &SessionRuntimeContext,
        _args: &Json,
        _record: &FileWriteAuditRecord,
    ) -> Result<(), AgentToolError> {
        Ok(())
    }
}

#[derive(Clone)]
pub struct EditFileTool {
    cfg: FileToolConfig,
    write_audit: Arc<dyn FileWriteAuditBackend>,
}

impl EditFileTool {
    pub fn new(cfg: FileToolConfig, write_audit: Arc<dyn FileWriteAuditBackend>) -> Self {
        Self { cfg, write_audit }
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct EditFileArgs {
    /// File to edit, relative to the working directory.
    pub path: String,
    /// The exact text to replace; it must occur exactly once.
    pub old_string: String,
    /// The replacement text.
    pub new_string: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct EditFileOutput {
    /// The Zone file this is (`cyfs:///…`), when it is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cyfs_url: Option<String>,
    pub matched: bool,
    pub changed: bool,
    #[serde(rename = "mode")]
    pub operation: String,
    #[serde(rename = "line")]
    pub line_no: Option<usize>,
    pub diff: String,
    pub diff_truncated: bool,
    #[serde(skip)]
    pub file_path: String,
}

#[async_trait]
impl TypedTool for EditFileTool {
    type Args = EditFileArgs;
    type Output = EditFileOutput;

    fn name(&self) -> &str {
        TOOL_EDIT_FILE
    }
    fn description(&self) -> &str {
        "Replace the one exact occurrence of old_string with new_string in a text file. Fails when old_string is absent or occurs more than once: include enough surrounding text to make it unique. Paths are relative to the working directory; paths outside it only where the run's filesystem policy allows."
    }
    fn calling(&self) -> CallingConventions {
        CallingConventions::ACTION
    }

    fn usage(&self) -> Option<String> {
        Some(
            "edit_file <path> --old-string <text> (--new-string <text> | --new-string-stdin)"
                .to_string(),
        )
    }

    fn parse_cli_args(
        &self,
        tokens: &[String],
        shell_cwd: Option<&Path>,
    ) -> Result<CliInvocation, AgentToolError> {
        parse_write_or_edit_cli(tokens, shell_cwd, WriteOrEditCliSpec::EDIT_FILE)
    }

    fn build_cmd_line(&self, args: &Self::Args) -> Option<String> {
        Some(build_edit_request_cmd_line(
            &args.path,
            args.old_string.as_str(),
        ))
    }

    fn build_summary(&self, output: &Self::Output) -> String {
        if output.changed {
            let line_text = output
                .line_no
                .map(|line| format!(" at line {line}"))
                .unwrap_or_default();
            format!(
                "edited {} with {}{line_text}",
                output.file_path, output.operation
            )
        } else if !output.matched {
            format!("edit {} skipped, old_string not found", output.file_path)
        } else {
            format!("edit {} made no change", output.file_path)
        }
    }

    fn build_output(&self, output: &Self::Output) -> Option<String> {
        (output.changed && !output.diff.trim().is_empty()).then(|| output.diff.clone())
    }

    fn build_title(&self, output: &Self::Output) -> Option<String> {
        let status = if !output.matched {
            "old_string not found".to_string()
        } else if output.changed {
            match output.line_no {
                Some(line) => format!("success (line {line})"),
                None => "success".to_string(),
            }
        } else {
            "no change".to_string()
        };
        Some(format!("{TOOL_EDIT_FILE} {} => {status}", output.file_path))
    }

    async fn execute(
        &self,
        ctx: &ToolCtx<'_>,
        args: Self::Args,
    ) -> Result<Self::Output, AgentToolError> {
        let file_path = args.path.trim().to_string();
        if file_path.is_empty() {
            return Err(AgentToolError::InvalidArgs(
                "missing required arg `path`".to_string(),
            ));
        }
        let old_string = args.old_string;
        if old_string.is_empty() {
            return Err(AgentToolError::InvalidArgs(
                "missing required arg `old_string`".to_string(),
            ));
        }
        let new_string = args.new_string;
        if old_string == new_string {
            return Err(AgentToolError::InvalidArgs(
                "`new_string` must be different from `old_string`".to_string(),
            ));
        }
        let abs_path = self
            .cfg
            .backend
            .resolve(
                &self.cfg.root_dir,
                &file_path,
                &self.cfg.allowed_write_roots,
            )
            .await?;

        if let Some(result) = self
            .cfg
            .backend
            .edit_once(&abs_path, &old_string, &new_string)
            .await
        {
            let result = result?;
            let original_content = String::from_utf8_lossy(&result.original).to_string();
            let updated_content = original_content.replacen(old_string.as_str(), &new_string, 1);
            let (diff, diff_truncated) = build_simple_diff(
                &file_path,
                &original_content,
                &updated_content,
                self.cfg.max_diff_lines,
            );
            return Ok(EditFileOutput {
                cyfs_url: self.cfg.cyfs_url(&abs_path),
                matched: true,
                changed: result.changed,
                operation: "replace".to_string(),
                line_no: Some(result.line),
                diff,
                diff_truncated,
                file_path,
            });
        }

        let original_content =
            String::from_utf8_lossy(&self.cfg.backend.read(&abs_path).await?).to_string();
        let matches: Vec<usize> = original_content
            .match_indices(old_string.as_str())
            .map(|(pos, _)| pos)
            .collect();
        let anchor_pos = match matches.as_slice() {
            [] => {
                return Err(AgentToolError::InvalidArgs(
                    "`old_string` was not found in the file".to_string(),
                ))
            }
            [pos] => *pos,
            _ => {
                return Err(AgentToolError::InvalidArgs(format!(
                    "`old_string` must match exactly once, found {} matches",
                    matches.len()
                )))
            }
        };

        let operation = "replace".to_string();
        let mut updated_content = original_content.clone();
        let end = anchor_pos + old_string.len();
        updated_content.replace_range(anchor_pos..end, &new_string);

        let changed = original_content != updated_content;
        if changed {
            self.cfg
                .ensure_write_size_allowed(&file_path, updated_content.len())?;
            self.cfg
                .backend
                .write(&abs_path, updated_content.as_bytes())
                .await?;
        }

        let (diff, diff_truncated) = build_simple_diff(
            &file_path,
            &original_content,
            &updated_content,
            self.cfg.max_diff_lines,
        );
        if changed {
            let audit_args = json!({
                "path": file_path,
                "old_string": old_string,
                "mode": operation,
            });
            if let Err(err) = self
                .write_audit
                .record_file_write(
                    ctx.session(),
                    &audit_args,
                    &FileWriteAuditRecord {
                        file_path: file_path.clone(),
                        operation: operation.clone(),
                        created: false,
                        changed,
                        bytes_before: original_content.len(),
                        bytes_after: updated_content.len(),
                        diff: diff.clone(),
                        diff_truncated,
                    },
                )
                .await
            {
                warn!(
                    "file_tool.edit_file_audit_failed: path={} operation={} err={}",
                    file_path, operation, err
                );
            }
        }

        let line_no = Some(
            original_content[..anchor_pos]
                .bytes()
                .filter(|b| *b == b'\n')
                .count()
                + 1,
        );
        Ok(EditFileOutput {
                cyfs_url: self.cfg.cyfs_url(&abs_path),
            matched: true,
            changed,
            operation,
            line_no,
            diff,
            diff_truncated,
            file_path,
        })
    }
}

#[derive(Clone)]
pub struct WriteFileTool {
    cfg: FileToolConfig,
    write_audit: Arc<dyn FileWriteAuditBackend>,
}

impl WriteFileTool {
    pub fn new(cfg: FileToolConfig, write_audit: Arc<dyn FileWriteAuditBackend>) -> Self {
        Self { cfg, write_audit }
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct WriteFileArgs {
    /// File to write, relative to the working directory.
    pub path: String,
    /// The text to write.
    pub content: String,
    /// `write` (default): create or overwrite; `append`: add to the end;
    /// `new`: create, fail if the file exists.
    #[serde(default)]
    pub mode: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct WriteFileOutput {
    /// The Zone file this is (`cyfs:///…`), when it is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cyfs_url: Option<String>,
    pub created: bool,
    pub changed: bool,
    pub bytes_written: usize,
    pub line_count: usize,
    #[serde(skip)]
    pub file_path: String,
    #[serde(skip)]
    pub operation: String,
    #[serde(skip)]
    pub content_preview: String,
    #[serde(skip)]
    pub content_len: usize,
    #[serde(skip)]
    pub bytes_after: usize,
}

#[async_trait]
impl TypedTool for WriteFileTool {
    type Args = WriteFileArgs;
    type Output = WriteFileOutput;

    fn name(&self) -> &str {
        TOOL_WRITE_FILE
    }
    fn description(&self) -> &str {
        "Write a text file: mode \"write\" (default) creates or overwrites it, \"append\" adds to its end, \"new\" creates it and fails if it exists. Parent directories are created. Paths are relative to the working directory; paths outside it only where the run's filesystem policy allows."
    }
    fn calling(&self) -> CallingConventions {
        CallingConventions::ACTION
    }

    fn usage(&self) -> Option<String> {
        Some(
            "write_file <path> [--mode new|append|write] (--content <text> | --content-stdin)"
                .to_string(),
        )
    }

    fn parse_cli_args(
        &self,
        tokens: &[String],
        shell_cwd: Option<&Path>,
    ) -> Result<CliInvocation, AgentToolError> {
        parse_write_or_edit_cli(tokens, shell_cwd, WriteOrEditCliSpec::WRITE_FILE)
    }

    fn build_cmd_line(&self, args: &Self::Args) -> Option<String> {
        let mode = normalize_write_mode(args.mode.as_deref()).unwrap_or("write");
        Some(build_write_request_cmd_line(&args.path, mode))
    }

    fn build_summary(&self, output: &Self::Output) -> String {
        format!(
            "{} {}, wrote {} bytes across {}",
            describe_write_operation(output.operation.as_str()),
            output.file_path,
            output.content_len,
            describe_line_count(output.line_count),
        )
    }

    fn build_title(&self, output: &Self::Output) -> Option<String> {
        let mode_label = match output.operation.as_str() {
            "append" => "append",
            "new" | "create" => "new",
            _ => "write",
        };
        Some(format!(
            "{TOOL_WRITE_FILE} {} mode={mode_label} => success ({} bytes)",
            output.file_path, output.bytes_after,
        ))
    }

    async fn execute(
        &self,
        ctx: &ToolCtx<'_>,
        args: Self::Args,
    ) -> Result<Self::Output, AgentToolError> {
        let file_path = args.path.trim().to_string();
        if file_path.is_empty() {
            return Err(AgentToolError::InvalidArgs(
                "missing required arg `path`".to_string(),
            ));
        }
        let content = args.content;
        let mode = normalize_write_mode(args.mode.as_deref())?;
        let abs_path = self
            .cfg
            .backend
            .resolve(
                &self.cfg.root_dir,
                &file_path,
                &self.cfg.allowed_write_roots,
            )
            .await?;

        let whole_mode = match mode {
            "append" => WholeWriteMode::Append,
            "new" => WholeWriteMode::CreateNew,
            _ => WholeWriteMode::Replace,
        };
        self.cfg.ensure_write_size_allowed(&file_path, content.len())?;
        self.cfg
            .ensure_new_names_portable(&file_path, &abs_path)
            .await?;
        if self.cfg.allow_create {
            if let Some(result) = self
                .cfg
                .backend
                .write_whole(&abs_path, whole_mode, content.as_bytes())
                .await
            {
                let result = result?;
                let operation = match mode {
                    "append" => "append",
                    "new" => "new",
                    _ if result.created => "create",
                    _ => "write",
                }
                .to_string();
                return Ok(WriteFileOutput {
                cyfs_url: self.cfg.cyfs_url(&abs_path),
                    created: result.created,
                    changed: result.changed,
                    bytes_written: result.size,
                    line_count: count_content_lines(&content),
                    file_path,
                    operation,
                    content_preview: build_content_preview(&content),
                    content_len: content.len(),
                    bytes_after: result.size,
                });
            }
        }

        let exists = self.cfg.backend.exists(&abs_path).await?;
        if mode == "new" && exists {
            return Err(AgentToolError::InvalidArgs(format!(
                "write mode `new` requires target file not exist: {file_path}"
            )));
        }

        let original_content = if exists {
            String::from_utf8_lossy(&self.cfg.backend.read(&abs_path).await?).to_string()
        } else {
            String::new()
        };
        let operation = if mode == "append" {
            "append"
        } else if mode == "new" {
            "new"
        } else if exists {
            "write"
        } else {
            "create"
        }
        .to_string();
        let updated_content = if mode == "append" {
            format!("{original_content}{}", content)
        } else {
            content.clone()
        };
        if !exists {
            self.cfg.ensure_create_allowed(&file_path)?;
        }
        self.cfg
            .ensure_write_size_allowed(&file_path, updated_content.len())?;

        self.cfg
            .backend
            .write(&abs_path, updated_content.as_bytes())
            .await?;

        let changed = original_content != updated_content;
        let (diff, diff_truncated) = build_simple_diff(
            &file_path,
            &original_content,
            &updated_content,
            self.cfg.max_diff_lines,
        );
        let audit_args = json!({
            "path": file_path,
            "mode": operation,
        });
        if let Err(err) = self
            .write_audit
            .record_file_write(
                ctx.session(),
                &audit_args,
                &FileWriteAuditRecord {
                    file_path: file_path.clone(),
                    operation: operation.clone(),
                    created: !exists,
                    changed,
                    bytes_before: original_content.len(),
                    bytes_after: updated_content.len(),
                    diff: diff.clone(),
                    diff_truncated,
                },
            )
            .await
        {
            warn!(
                "file_tool.write_file_audit_failed: path={} operation={} err={}",
                file_path, operation, err
            );
        }

        let written_lines = count_content_lines(&content);
        Ok(WriteFileOutput {
                cyfs_url: self.cfg.cyfs_url(&abs_path),
            created: !exists,
            changed,
            bytes_written: updated_content.len(),
            line_count: written_lines,
            file_path,
            operation,
            content_preview: build_content_preview(&content),
            content_len: content.len(),
            bytes_after: updated_content.len(),
        })
    }
}

#[derive(Clone, Debug)]
pub struct ReadFileTool {
    cfg: FileToolConfig,
}

impl ReadFileTool {
    pub fn new(cfg: FileToolConfig) -> Self {
        Self { cfg }
    }
}

/*

ReadFileTool 构造 AgentToolResult
cmd_name : read $path $first_chunk $range
summary :
    成功：read $path $first_chunk $range 成功，共读取 $bytes 字节，一共多少行。
    ```content
    200: line-1
    201: line-2
    ... truncated to 200 lines
    ```
details:
    "content": $read_result
*/

#[derive(Deserialize, JsonSchema)]
pub struct ReadFileArgs {
    /// File to read, relative to the working directory.
    pub path: String,
    /// 1-based line range: "120-200", "120:$" (to the end), "120:+20"
    /// (20 lines from 120); negative numbers count from the end ("-50:$").
    #[serde(default)]
    pub range: Option<Json>,
    /// Start the read at the first occurrence of this text (range then
    /// counts from there).
    #[serde(default)]
    pub first_chunk: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct ReadFileOutput {
    /// What was read, resolved: the absolute path (an object's id or URL).
    pub path: String,
    /// The Zone file this is (`cyfs:///…`), when it is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cyfs_url: Option<String>,
    pub content: String,
    pub matched: bool,
    pub line_range: String,
    pub bytes: usize,
    pub line_count: usize,
    /// Lines of the whole file.
    pub total_lines: usize,
    pub start_line: Option<usize>,
    pub end_line: Option<usize>,
    pub preview_truncated: bool,
    #[serde(skip)]
    pub file_path: String,
    #[serde(skip)]
    pub preview: ReadPreview,
    #[serde(skip)]
    pub first_chunk: bool,
    #[serde(skip)]
    pub cmd_line: String,
}

/// The numbered lines of a read the model is shown.
#[derive(Debug, Default)]
pub struct ReadPreview {
    pub text: String,
    /// Lines shown (a cut line counts).
    pub shown: usize,
    /// A line longer than the room left: (line number, bytes shown, bytes).
    pub cut: Option<(usize, usize, usize)>,
}

impl ReadFileOutput {
    fn last_shown(&self) -> Option<usize> {
        self.start_line
            .filter(|_| self.preview.shown > 0)
            .map(|start| start + self.preview.shown - 1)
    }

    /// Lines of the read that are not shown (`(first, last)`).
    fn not_shown(&self) -> Option<(usize, usize)> {
        let end = self.end_line?;
        let next = self.last_shown().map_or(self.start_line?, |last| last + 1);
        (next <= end).then_some((next, end))
    }

    /// The read is shown in full but the file goes on after it: the last
    /// line shown.
    fn file_goes_on(&self) -> Option<usize> {
        let last = self.last_shown()?;
        (self.not_shown().is_none() && self.preview.cut.is_none() && last < self.total_lines)
            .then_some(last)
    }
}

#[async_trait]
impl TypedTool for ReadFileTool {
    fn idempotent(&self) -> bool {
        true
    }

    type Args = ReadFileArgs;
    type Output = ReadFileOutput;

    fn name(&self) -> &str {
        TOOL_READ_FILE
    }
    fn description(&self) -> &str {
        "Read a text file. range selects 1-based lines (\"120-200\", \"120:$\", \"120:+20\", \"-50:$\" for the last 50); first_chunk starts the read at the first occurrence of that text. Paths are relative to the working directory; paths outside it only where the run's filesystem policy allows."
    }
    fn calling(&self) -> CallingConventions {
        CallingConventions::from_legacy(true, false, true)
    }

    fn usage(&self) -> Option<String> {
        Some("read_file <path> [range] [first_chunk]\n\trange: 1-based; supports negative/$/+N, and applies within first_chunk slice".to_string())
    }

    fn parse_bash_args(
        &self,
        tokens: &[String],
        shell_cwd: Option<&Path>,
    ) -> Result<Json, AgentToolError> {
        let mut args = parse_read_file_bash_args(tokens)?;
        if let Some(cwd) = shell_cwd {
            rewrite_read_file_path_with_shell_cwd(&mut args, cwd);
        }
        Ok(args)
    }

    fn parse_cli_args(
        &self,
        tokens: &[String],
        shell_cwd: Option<&Path>,
    ) -> Result<CliInvocation, AgentToolError> {
        let mut args = parse_read_file_bash_args(tokens)?;
        if let Some(cwd) = shell_cwd {
            rewrite_read_file_path_with_shell_cwd(&mut args, cwd);
        }
        Ok(CliInvocation::Json {
            args,
            content_input: None,
        })
    }

    fn cli_plain_text_stdout(&self) -> bool {
        true
    }

    fn build_cmd_line(&self, args: &Self::Args) -> Option<String> {
        Some(build_read_result_cmd_line(
            &args.path,
            args.first_chunk.as_deref(),
            args.range.as_ref(),
        ))
    }

    fn build_summary(&self, output: &Self::Output) -> String {
        if !output.matched {
            return format!(
                "first_chunk was not found in {}: nothing read",
                output.file_path
            );
        }
        let Some(last) = output.last_shown() else {
            return format!(
                "{}: read 0 lines (the file has {})",
                output.file_path,
                describe_line_count(output.total_lines)
            );
        };
        let first = output.start_line.unwrap_or(last);
        let mut summary = format!(
            "{}: shown lines {first}–{last} of {} ({} bytes read)",
            output.file_path, output.total_lines, output.bytes
        );
        if let Some((line, shown, bytes)) = output.preview.cut {
            summary.push_str(&format!("; line {line} cut at {shown} of {bytes} bytes"));
        }
        if let Some((next, end)) = output.not_shown() {
            summary.push_str(&format!("; lines {next}–{end} not shown"));
        }
        summary
    }

    fn build_output(&self, output: &Self::Output) -> Option<String> {
        if output.preview.text.is_empty() {
            return None;
        }
        let mut text = output.preview.text.clone();
        if let Some((line, shown, bytes)) = output.preview.cut {
            text.push_str(&format!("\n[line {line} has {bytes} bytes, the first {shown} are shown"));
            if Path::new(&output.path).is_absolute() {
                text.push_str(&format!(
                    "; read the rest with a command such as `sed -n '{line}p' {} | cut -b {}-{}`",
                    output.path,
                    shown + 1,
                    shown + READ_FILE_PREVIEW_DEFAULT_BYTES
                ));
            }
            text.push(']');
        }
        let without_chunk = if output.first_chunk {
            " and without first_chunk (these are lines of the whole file)"
        } else {
            ""
        };
        let page = output.preview.shown.max(1);
        if let Some((next, end)) = output.not_shown() {
            text.push_str(&format!(
                "\n[lines {next}–{end} not shown: read again with range={next}-{}{without_chunk}]",
                end.min(next + page - 1),
            ));
        } else if let Some(last) = output.file_goes_on() {
            text.push_str(&format!(
                "\n[shown lines {}–{last} of {}; the next lines: range={}-{}{without_chunk}]",
                output.start_line.unwrap_or(last),
                output.total_lines,
                last + 1,
                output.total_lines.min(last + page),
            ));
        }
        Some(text)
    }

    fn build_hints(&self, output: &Self::Output) -> Vec<crate::ResultHint> {
        if output.not_shown().is_none()
            && output.preview.cut.is_none()
            && output.file_goes_on().is_none()
        {
            return Vec::new();
        }
        vec![crate::ResultHint {
            text: READ_PAGING_HINT.to_string(),
            once: Some(READ_PAGING_HINT_KEY.to_string()),
        }]
    }

    fn build_title(&self, output: &Self::Output) -> Option<String> {
        Some(format!(
            "{} => {}",
            output.cmd_line,
            if output.matched {
                "success"
            } else {
                "anchor not found"
            }
        ))
    }

    async fn execute(
        &self,
        ctx: &ToolCtx<'_>,
        args: Self::Args,
    ) -> Result<Self::Output, AgentToolError> {
        let file_path = args.path.trim().to_string();
        if file_path.is_empty() {
            return Err(AgentToolError::InvalidArgs(
                "missing required arg `path`".to_string(),
            ));
        }
        let preview_bytes = (ctx.session().effective_read_token_limit() as usize)
            .saturating_mul(4)
            .saturating_sub(READ_FILE_PREVIEW_RESERVE_BYTES)
            .max(1024);
        let abs_path = self
            .cfg
            .backend
            .resolve(&self.cfg.root_dir, &file_path, &self.cfg.allowed_read_roots)
            .await?;

        let raw = self.cfg.backend.read(&abs_path).await?;
        if looks_binary(&raw) {
            return Err(AgentToolError::InvalidArgs(format!(
                "`{file_path}` is a binary file ({} bytes): read_file only reads text. Use llm_understand_media for images, PDFs and office documents, or a shell command that converts or inspects the format.",
                raw.len()
            )));
        }
        let full_content = String::from_utf8_lossy(&raw).to_string();
        let first_chunk = args.first_chunk.clone();
        let (chunk_content, matched, chunk_start_line) =
            if let Some(first_chunk) = first_chunk.as_deref() {
                if let Some(pos) = full_content.find(first_chunk) {
                    (
                        full_content[pos..].to_string(),
                        true,
                        full_content[..pos].bytes().filter(|b| *b == b'\n').count() + 1,
                    )
                } else {
                    (String::new(), false, 1usize)
                }
            } else {
                (full_content.clone(), true, 1usize)
            };

        let chunk_lines = split_lines_preserve_ending(&chunk_content);
        let total_chunk_lines = chunk_lines.len();
        let (range_start, range_end, line_range_label) =
            if let Some((start, end)) = parse_line_range(args.range.as_ref(), total_chunk_lines)? {
                (start, end, format!("{start}-{end}"))
            } else if total_chunk_lines == 0 {
                (1usize, 0usize, String::new())
            } else {
                (1usize, total_chunk_lines, String::new())
            };
        let selected_start_idx = range_start.saturating_sub(1).min(total_chunk_lines);
        let selected_end_idx = range_end.min(total_chunk_lines);
        let selected_lines = if selected_start_idx < selected_end_idx {
            chunk_lines[selected_start_idx..selected_end_idx].to_vec()
        } else {
            Vec::new()
        };
        let content = selected_lines.concat();
        let read_line_count = selected_lines.len();
        let start_line = if read_line_count == 0 {
            None
        } else {
            Some(chunk_start_line + selected_start_idx)
        };
        let end_line = start_line.map(|start| start + read_line_count.saturating_sub(1));
        let preview = build_read_file_output_preview(start_line, &selected_lines, preview_bytes);
        let preview_truncated = preview.shown < read_line_count || preview.cut.is_some();
        let bytes = content.len();
        let cmd_line =
            build_read_result_cmd_line(&file_path, first_chunk.as_deref(), args.range.as_ref());
        Ok(ReadFileOutput {
            path: abs_path.to_string_lossy().to_string(),
            cyfs_url: self.cfg.cyfs_url(&abs_path),
            content,
            matched,
            line_range: line_range_label,
            bytes,
            line_count: read_line_count,
            total_lines: count_content_lines(&full_content),
            start_line,
            end_line,
            preview_truncated,
            file_path,
            preview,
            first_chunk: first_chunk.is_some(),
            cmd_line,
        })
    }
}

pub fn parse_read_file_bash_args(tokens: &[String]) -> Result<Json, AgentToolError> {
    let mut out = serde_json::Map::<String, Json>::new();
    if tokens.is_empty() {
        return Err(AgentToolError::InvalidArgs(
            "missing required arg `path`".to_string(),
        ));
    }

    let has_key_value = tokens.iter().any(|token| token.contains('='));
    if has_key_value {
        if tokens.iter().any(|token| !token.contains('=')) {
            return Err(AgentToolError::InvalidArgs(
                "read_file bash args cannot mix positional args with key=value args".to_string(),
            ));
        }
        for token in tokens {
            let (raw_key, raw_value) = token.split_once('=').ok_or_else(|| {
                AgentToolError::InvalidArgs("invalid key=value token".to_string())
            })?;
            let key = raw_key.trim();
            if key.is_empty() {
                return Err(AgentToolError::InvalidArgs(
                    "arg key cannot be empty".to_string(),
                ));
            }
            if key != "path" && key != "range" && key != "first_chunk" {
                return Err(AgentToolError::InvalidArgs(format!(
                    "unsupported read_file arg `{key}`"
                )));
            }
            out.insert(key.to_string(), Json::String(raw_value.trim().to_string()));
        }
    } else {
        if tokens.len() > 3 {
            return Err(AgentToolError::InvalidArgs(format!(
                "too many positional args for tool `{}`: got {}, max 3",
                TOOL_READ_FILE,
                tokens.len()
            )));
        }
        if let Some(path) = tokens.first() {
            out.insert("path".to_string(), Json::String(path.trim().to_string()));
        }
        if let Some(range) = tokens.get(1) {
            out.insert("range".to_string(), Json::String(range.trim().to_string()));
        }
        if let Some(first_chunk) = tokens.get(2) {
            out.insert(
                "first_chunk".to_string(),
                Json::String(first_chunk.trim().to_string()),
            );
        }
    }

    if out
        .get("path")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .is_none()
    {
        return Err(AgentToolError::InvalidArgs(
            "missing required arg `path`".to_string(),
        ));
    }

    Ok(Json::Object(out))
}

pub fn rewrite_read_file_path_with_shell_cwd(args: &mut Json, shell_cwd: &Path) {
    let Some(map) = args.as_object_mut() else {
        return;
    };
    let Some(raw_path) = map.get("path").and_then(|value| value.as_str()) else {
        return;
    };

    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return;
    }
    let parsed = Path::new(trimmed);
    if parsed.is_absolute() {
        return;
    }

    let joined = shell_cwd.join(parsed);
    map.insert(
        "path".to_string(),
        Json::String(joined.to_string_lossy().to_string()),
    );
}

fn normalize_write_mode(raw: Option<&str>) -> Result<&'static str, AgentToolError> {
    let raw = raw.unwrap_or("write");
    match raw.trim().to_ascii_lowercase().as_str() {
        "new" | "create" => Ok("new"),
        "append" => Ok("append"),
        "" | "write" | "overwrite" => Ok("write"),
        other => Err(AgentToolError::InvalidArgs(format!(
            "invalid write mode `{other}`, expected new/append/write"
        ))),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LineMarker {
    Index(i64),
    End,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RangeDefaultEnd {
    SameAsStart,
    End,
    TailIfStartNegative,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct LineRangeSpec {
    start: Option<LineMarker>,
    end: Option<LineMarker>,
    count: Option<usize>,
    default_end: RangeDefaultEnd,
}

fn parse_line_range(
    raw: Option<&Json>,
    total_lines: usize,
) -> Result<Option<(usize, usize)>, AgentToolError> {
    let Some(spec) = parse_line_range_spec(raw)? else {
        return Ok(None);
    };
    let (start, end) = resolve_line_range(spec, total_lines)?;
    Ok(Some((start, end)))
}

fn parse_line_range_spec(raw: Option<&Json>) -> Result<Option<LineRangeSpec>, AgentToolError> {
    let Some(raw) = raw else {
        return Ok(None);
    };

    if let Some(obj) = raw.as_object() {
        let start = obj
            .get("start")
            .map(|v| parse_line_marker_json(v, "range.start"))
            .transpose()?;
        let end = obj
            .get("end")
            .map(|v| parse_line_marker_json(v, "range.end"))
            .transpose()?;
        let count = obj
            .get("count")
            .map(|v| parse_line_count_json(v, "range.count"))
            .transpose()?;
        if count.is_some() && end.is_some() {
            return Err(AgentToolError::InvalidArgs(
                "range cannot set both `end` and `count`".to_string(),
            ));
        }
        if count.is_some() && start.is_none() {
            return Err(AgentToolError::InvalidArgs(
                "range.count requires range.start".to_string(),
            ));
        }
        if start.is_none() && end.is_none() && count.is_none() {
            return Err(AgentToolError::InvalidArgs(
                "range object must contain at least one of start/end/count".to_string(),
            ));
        }
        return Ok(Some(LineRangeSpec {
            start,
            end,
            count,
            default_end: RangeDefaultEnd::TailIfStartNegative,
        }));
    } else if let Some(arr) = raw.as_array() {
        if arr.is_empty() || arr.len() > 2 {
            return Err(AgentToolError::InvalidArgs(
                "range array must be [start] or [start,end]".to_string(),
            ));
        }
        let start = parse_line_marker_json(&arr[0], "range[0]")?;
        let end = if arr.len() == 2 {
            Some(parse_line_marker_json(&arr[1], "range[1]")?)
        } else {
            None
        };
        return Ok(Some(LineRangeSpec {
            start: Some(start),
            end,
            count: None,
            default_end: RangeDefaultEnd::SameAsStart,
        }));
    } else if raw.is_i64() || raw.is_u64() {
        let marker = parse_line_marker_json(raw, "range")?;
        return Ok(Some(LineRangeSpec {
            start: Some(marker),
            end: None,
            count: None,
            default_end: RangeDefaultEnd::SameAsStart,
        }));
    } else if let Some(text) = raw.as_str() {
        return parse_line_range_text(text);
    }

    Err(AgentToolError::InvalidArgs(
        "range must be string/number/array/object".to_string(),
    ))
}

fn parse_line_range_text(raw: &str) -> Result<Option<LineRangeSpec>, AgentToolError> {
    let text = raw.trim();
    if text.is_empty() || text == "-" {
        return Ok(None);
    }
    if text.contains(',') || text.contains(':') {
        let has_comma = text.contains(',');
        let has_colon = text.contains(':');
        if has_comma && has_colon {
            return Err(AgentToolError::InvalidArgs(format!(
                "invalid range text `{raw}`"
            )));
        }
        let delim = if has_comma { ',' } else { ':' };
        let parts = text.split(delim).collect::<Vec<_>>();
        if parts.len() != 2 {
            return Err(AgentToolError::InvalidArgs(format!(
                "invalid range text `{raw}`"
            )));
        }
        let start = if parts[0].trim().is_empty() {
            None
        } else {
            Some(parse_line_marker_token(parts[0].trim(), raw)?)
        };
        let end_text = parts[1].trim();
        if end_text.starts_with('+') {
            if start.is_none() {
                return Err(AgentToolError::InvalidArgs(format!(
                    "range `{raw}` with `+count` requires start"
                )));
            }
            let count = parse_line_count_text(end_text, raw)?;
            return Ok(Some(LineRangeSpec {
                start,
                end: None,
                count: Some(count),
                default_end: RangeDefaultEnd::SameAsStart,
            }));
        }
        let end = if end_text.is_empty() {
            None
        } else {
            Some(parse_line_marker_token(end_text, raw)?)
        };
        return Ok(Some(LineRangeSpec {
            start,
            end,
            count: None,
            default_end: RangeDefaultEnd::End,
        }));
    }

    if let Some((left, right)) = text.split_once('-') {
        let left_trim = left.trim();
        let right_trim = right.trim();
        if !left_trim.is_empty()
            && !right_trim.is_empty()
            && left_trim.chars().all(|ch| ch.is_ascii_digit())
            && right_trim.chars().all(|ch| ch.is_ascii_digit())
        {
            let start = parse_line_marker_token(left_trim, raw)?;
            let end = parse_line_marker_token(right_trim, raw)?;
            return Ok(Some(LineRangeSpec {
                start: Some(start),
                end: Some(end),
                count: None,
                default_end: RangeDefaultEnd::SameAsStart,
            }));
        }
    }

    let marker = parse_line_marker_token(text, raw)?;
    Ok(Some(LineRangeSpec {
        start: Some(marker),
        end: None,
        count: None,
        default_end: RangeDefaultEnd::SameAsStart,
    }))
}

fn parse_line_marker_token(raw: &str, range_text: &str) -> Result<LineMarker, AgentToolError> {
    let token = raw.trim();
    if token == "$" {
        return Ok(LineMarker::End);
    }
    if token.starts_with('+') {
        return Err(AgentToolError::InvalidArgs(format!(
            "invalid range text `{range_text}`"
        )));
    }
    let value = token
        .parse::<i64>()
        .map_err(|_| AgentToolError::InvalidArgs(format!("invalid range text `{range_text}`")))?;
    if value == 0 {
        return Err(AgentToolError::InvalidArgs(
            "range must be 1-based, zero is invalid".to_string(),
        ));
    }
    Ok(LineMarker::Index(value))
}

fn parse_line_count_text(raw: &str, range_text: &str) -> Result<usize, AgentToolError> {
    let token = raw.trim();
    let Some(count_text) = token.strip_prefix('+') else {
        return Err(AgentToolError::InvalidArgs(format!(
            "invalid range text `{range_text}`"
        )));
    };
    let count_u64 = count_text
        .trim()
        .parse::<u64>()
        .map_err(|_| AgentToolError::InvalidArgs(format!("invalid range text `{range_text}`")))?;
    if count_u64 == 0 {
        return Err(AgentToolError::InvalidArgs(
            "range count must be positive integer".to_string(),
        ));
    }
    u64_to_usize_arg(count_u64, "count")
}

fn parse_line_marker_json(value: &Json, name: &str) -> Result<LineMarker, AgentToolError> {
    if let Some(text) = value.as_str() {
        return parse_line_marker_token(text, name);
    }
    if let Some(v) = value.as_i64() {
        if v == 0 {
            return Err(AgentToolError::InvalidArgs(format!(
                "{name} must be non-zero integer"
            )));
        }
        return Ok(LineMarker::Index(v));
    }
    if let Some(v) = value.as_u64() {
        let as_i64 = i64::try_from(v)
            .map_err(|_| AgentToolError::InvalidArgs(format!("{name} is too large")))?;
        return Ok(LineMarker::Index(as_i64));
    }
    Err(AgentToolError::InvalidArgs(format!(
        "{name} must be integer or `$`"
    )))
}

fn parse_line_count_json(value: &Json, name: &str) -> Result<usize, AgentToolError> {
    let count_u64 = value
        .as_u64()
        .ok_or_else(|| AgentToolError::InvalidArgs(format!("{name} must be positive integer")))?;
    if count_u64 == 0 {
        return Err(AgentToolError::InvalidArgs(format!(
            "{name} must be positive integer"
        )));
    }
    u64_to_usize_arg(count_u64, "count")
}

fn resolve_line_range(
    spec: LineRangeSpec,
    total_lines: usize,
) -> Result<(usize, usize), AgentToolError> {
    let total_i64 = i64::try_from(total_lines)
        .map_err(|_| AgentToolError::InvalidArgs("file is too large".to_string()))?;
    let start_marker = spec.start.unwrap_or(LineMarker::Index(1));
    let start_raw = resolve_line_marker(start_marker, total_i64);
    let end_raw = if let Some(count) = spec.count {
        let count_i64 = i64::try_from(count)
            .map_err(|_| AgentToolError::InvalidArgs("range count is too large".to_string()))?;
        start_raw
            .checked_add(count_i64 - 1)
            .ok_or_else(|| AgentToolError::InvalidArgs("range end overflow".to_string()))?
    } else if let Some(end_marker) = spec.end {
        resolve_line_marker(end_marker, total_i64)
    } else {
        match spec.default_end {
            RangeDefaultEnd::SameAsStart => start_raw,
            RangeDefaultEnd::End => total_i64,
            RangeDefaultEnd::TailIfStartNegative => {
                if matches!(start_marker, LineMarker::Index(v) if v < 0) {
                    total_i64
                } else {
                    start_raw
                }
            }
        }
    };
    let start_clamped = start_raw.clamp(1, total_i64.saturating_add(1));
    let end_clamped = end_raw.clamp(0, total_i64);
    let start = usize::try_from(start_clamped)
        .map_err(|_| AgentToolError::InvalidArgs("range start out of bounds".to_string()))?;
    let end = usize::try_from(end_clamped)
        .map_err(|_| AgentToolError::InvalidArgs("range end out of bounds".to_string()))?;
    Ok((start, end))
}

fn resolve_line_marker(marker: LineMarker, total_lines: i64) -> i64 {
    match marker {
        LineMarker::End => total_lines,
        LineMarker::Index(v) if v > 0 => v,
        LineMarker::Index(v) => total_lines.saturating_add(v).saturating_add(1),
    }
}

fn compact_cmd_param_preview(raw: &str) -> String {
    let escaped = raw
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\r', "\\r")
        .replace('\n', "\\n");
    let total_lines = if raw.is_empty() {
        0
    } else {
        raw.lines().count().max(1)
    };
    let total_chars = escaped.chars().count();
    if total_chars <= CMD_PARAM_PREVIEW_KEEP_CHARS * 2 {
        return escaped;
    }
    let head: String = escaped.chars().take(CMD_PARAM_PREVIEW_KEEP_CHARS).collect();
    let tail: String = escaped
        .chars()
        .rev()
        .take(CMD_PARAM_PREVIEW_KEEP_CHARS)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{head}...(total {total_lines} lines)...{tail}")
}

fn build_read_result_cmd_line(
    path: &str,
    first_chunk: Option<&str>,
    range: Option<&Json>,
) -> String {
    let mut cmd = format!("{TOOL_READ_FILE} {path}");
    if let Some(first_chunk) = first_chunk {
        cmd.push_str(
            format!(
                " first_chunk=\"{}\"",
                compact_cmd_param_preview(first_chunk)
            )
            .as_str(),
        );
    }
    if let Some(range) = range {
        let range_text = range
            .as_str()
            .map(|value| value.to_string())
            .unwrap_or_else(|| serde_json::to_string(range).unwrap_or_else(|_| "null".to_string()));
        if !range_text.trim().is_empty() {
            cmd.push_str(format!(" range={range_text}").as_str());
        }
    }
    cmd
}

fn build_write_request_cmd_line(path: &str, mode: &str) -> String {
    let mode_text = match mode {
        "append" => "append",
        "new" | "create" => "new",
        _ => "write",
    };
    format!("{TOOL_WRITE_FILE} {path} mode={mode_text}")
}

fn build_edit_request_cmd_line(path: &str, old_string: &str) -> String {
    format!(
        "{TOOL_EDIT_FILE} {path} old_string=\"{}\"",
        compact_cmd_param_preview(old_string)
    )
}

fn split_lines_preserve_ending(content: &str) -> Vec<String> {
    if content.is_empty() {
        return Vec::new();
    }
    content
        .split_inclusive('\n')
        .map(|line| line.to_string())
        .collect()
}

fn build_read_file_output_preview(
    start_line: Option<usize>,
    selected_lines: &[String],
    max_bytes: usize,
) -> ReadPreview {
    let mut preview = ReadPreview::default();
    let Some(start_line) = start_line else {
        return preview;
    };
    for (idx, line) in selected_lines
        .iter()
        .take(READ_FILE_PREVIEW_MAX_LINES)
        .enumerate()
    {
        let line_no = start_line + idx;
        let body = line.trim_end_matches(['\r', '\n']);
        let prefix = format!("{line_no}: ");
        let sep = usize::from(idx > 0);
        if preview.text.len() + sep + prefix.len() + body.len() > max_bytes {
            if idx == 0 {
                let mut keep = max_bytes.saturating_sub(prefix.len()).min(body.len());
                while !body.is_char_boundary(keep) {
                    keep -= 1;
                }
                preview.text.push_str(&prefix);
                preview.text.push_str(&body[..keep]);
                preview.shown = 1;
                preview.cut = Some((line_no, keep, body.len()));
            }
            break;
        }
        if sep == 1 {
            preview.text.push('\n');
        }
        preview.text.push_str(&prefix);
        preview.text.push_str(body);
        preview.shown += 1;
    }
    preview
}

fn count_content_lines(content: &str) -> usize {
    split_lines_preserve_ending(content).len()
}

fn describe_line_count(line_count: usize) -> String {
    match line_count {
        1 => "1 line".to_string(),
        _ => format!("{line_count} lines"),
    }
}

fn describe_write_operation(operation: &str) -> &'static str {
    match operation {
        "append" => "appended",
        "new" | "create" => "created",
        _ => "wrote",
    }
}

fn build_content_preview(content: &str) -> String {
    let lines = split_lines_preserve_ending(content);
    let mut out = String::new();
    for (idx, line) in lines.iter().take(READ_FILE_PREVIEW_MAX_LINES).enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(line.trim_end_matches(['\r', '\n']));
    }
    if lines.len() > READ_FILE_PREVIEW_MAX_LINES {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(format!("... truncated to {} lines", READ_FILE_PREVIEW_MAX_LINES).as_str());
    }
    out
}

fn build_simple_diff(
    display_path: &str,
    before: &str,
    after: &str,
    max_diff_lines: usize,
) -> (String, bool) {
    let before_lines = before.lines().collect::<Vec<_>>();
    let after_lines = after.lines().collect::<Vec<_>>();
    let mut body = Vec::new();
    let max_len = before_lines.len().max(after_lines.len());
    for idx in 0..max_len {
        let old = before_lines.get(idx).copied();
        let new = after_lines.get(idx).copied();
        match (old, new) {
            (Some(a), Some(b)) if a == b => body.push(format!(" {a}")),
            (Some(a), Some(b)) => {
                body.push(format!("-{a}"));
                body.push(format!("+{b}"));
            }
            (Some(a), None) => body.push(format!("-{a}")),
            (None, Some(b)) => body.push(format!("+{b}")),
            (None, None) => {}
        }
    }
    let mut diff = Vec::new();
    diff.push(format!("--- a/{display_path}"));
    diff.push(format!("+++ b/{display_path}"));
    diff.push(format!(
        "@@ -1,{} +1,{} @@",
        before_lines.len(),
        after_lines.len()
    ));
    diff.extend(body);
    if max_diff_lines != usize::MAX && diff.len() > max_diff_lines {
        diff.truncate(max_diff_lines);
        diff.push("... [diff truncated]".to_string());
        return (diff.join("\n"), true);
    }
    (diff.join("\n"), false)
}

/// Shared shape for the `write_file` and `edit_file` CLI parsers — the
/// two tools share path + a stdin-capable content field, and `edit_file`
/// adds a required `--old-string` argument.
#[derive(Clone, Copy)]
pub(crate) struct WriteOrEditCliSpec {
    pub tool_name: &'static str,
    pub extra_required: Option<(&'static str, &'static str)>,
    pub content_flag: &'static str,
    pub content_stdin_flag: &'static str,
    pub content_field: &'static str,
}

impl WriteOrEditCliSpec {
    pub const WRITE_FILE: Self = Self {
        tool_name: TOOL_WRITE_FILE,
        extra_required: None,
        content_flag: "--content",
        content_stdin_flag: "--content-stdin",
        content_field: "content",
    };
    pub const EDIT_FILE: Self = Self {
        tool_name: TOOL_EDIT_FILE,
        extra_required: Some(("--old-string", "old_string")),
        content_flag: "--new-string",
        content_stdin_flag: "--new-string-stdin",
        content_field: "new_string",
    };

    fn usage_err(&self, msg: impl Into<String>) -> AgentToolError {
        AgentToolError::InvalidArgs(format!("{} ({})", msg.into(), self.tool_name))
    }
}

pub(crate) fn parse_write_or_edit_cli(
    tokens: &[String],
    shell_cwd: Option<&Path>,
    spec: WriteOrEditCliSpec,
) -> Result<CliInvocation, AgentToolError> {
    if tokens.is_empty() {
        return Err(spec.usage_err("missing required arg `path`"));
    }
    let mut path: Option<String> = None;
    let mut mode: Option<String> = None;
    let mut content: Option<ContentInput> = None;
    let mut extra: Option<String> = None;
    let mut idx = 0usize;

    while idx < tokens.len() {
        let token = tokens[idx].as_str();
        if token == "--mode" {
            idx += 1;
            mode = Some(
                tokens
                    .get(idx)
                    .ok_or_else(|| spec.usage_err("missing value for `--mode`"))?
                    .clone(),
            );
        } else if token == spec.content_flag {
            idx += 1;
            content = Some(ContentInput::Inline(
                tokens
                    .get(idx)
                    .ok_or_else(|| {
                        spec.usage_err(format!("missing value for `{}`", spec.content_flag))
                    })?
                    .clone(),
            ));
        } else if token == spec.content_stdin_flag {
            content = Some(ContentInput::Stdin);
        } else if let Some((flag, _field)) = spec.extra_required.filter(|(f, _)| token == *f) {
            idx += 1;
            extra = Some(
                tokens
                    .get(idx)
                    .ok_or_else(|| spec.usage_err(format!("missing value for `{flag}`")))?
                    .clone(),
            );
        } else if token.starts_with("--") {
            return Err(spec.usage_err(format!("unsupported flag `{token}`")));
        } else if let Some((key, value)) = token.split_once('=') {
            match key {
                "path" => path = Some(value.to_string()),
                "mode" => mode = Some(value.to_string()),
                k if k == spec.content_field => {
                    content = Some(ContentInput::Inline(value.to_string()))
                }
                k if k == format!("{}_stdin", spec.content_field) => {
                    if value == "true" {
                        content = Some(ContentInput::Stdin);
                    } else {
                        return Err(spec.usage_err(format!(
                            "{}_stdin must be `true` when provided",
                            spec.content_field
                        )));
                    }
                }
                k if matches!(spec.extra_required, Some((_, field)) if field == k) => {
                    extra = Some(value.to_string());
                }
                _ => return Err(spec.usage_err(format!("unsupported arg `{key}`"))),
            }
        } else if path.is_none() {
            path = Some(token.to_string());
        } else {
            return Err(spec.usage_err(format!("unexpected positional arg `{token}`")));
        }
        idx += 1;
    }

    let path = path.ok_or_else(|| spec.usage_err("missing required arg `path`"))?;
    let content = content.ok_or_else(|| {
        spec.usage_err(format!(
            "one of `{}` or `{}` is required",
            spec.content_flag, spec.content_stdin_flag
        ))
    })?;
    if let Some((flag, _)) = spec.extra_required {
        if extra.is_none() {
            return Err(spec.usage_err(format!("missing required arg `{flag}`")));
        }
    }

    let mut args = serde_json::Map::<String, Json>::new();
    let path = match shell_cwd {
        Some(cwd) => rewrite_path_with_shell_cwd(path, cwd),
        None => path,
    };
    args.insert("path".to_string(), Json::String(path));
    if let Some(mode) = mode {
        args.insert("mode".to_string(), Json::String(mode));
    }
    if let (Some((_, field)), Some(value)) = (spec.extra_required, extra) {
        args.insert(field.to_string(), Json::String(value));
    }

    Ok(CliInvocation::Json {
        args: Json::Object(args),
        content_input: Some((spec.content_field.to_string(), content)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn test_session() -> SessionRuntimeContext {
        SessionRuntimeContext {
            trace_id: "trace".to_string(),
            agent_name: "agent".to_string(),
            behavior: "test".to_string(),
            tool_call_index: 0,
            wakeup_id: "wake".to_string(),
            session_id: "session".to_string(),
            read_token_limit: crate::DEFAULT_READ_TOKEN_LIMIT,
        }
    }

    fn pr(value: Json, total: usize) -> Result<Option<(usize, usize)>, AgentToolError> {
        parse_line_range(Some(&value), total)
    }

    #[test]
    fn parse_line_range_text_formats() {
        assert_eq!(pr(json!("10,20"), 100).expect("parse"), Some((10, 20)));
        assert_eq!(pr(json!("10:20"), 100).expect("parse"), Some((10, 20)));
        assert_eq!(pr(json!("10"), 100).expect("parse"), Some((10, 10)));
        assert_eq!(pr(json!("10,+5"), 100).expect("parse"), Some((10, 14)));
        assert_eq!(pr(json!(",30"), 100).expect("parse"), Some((1, 30)));
        assert_eq!(pr(json!("-30,"), 100).expect("parse"), Some((71, 100)));
        assert_eq!(pr(json!("-30,$"), 100).expect("parse"), Some((71, 100)));
        assert_eq!(pr(json!("-1"), 100).expect("parse"), Some((100, 100)));
        assert_eq!(pr(json!("-5,-1"), 100).expect("parse"), Some((96, 100)));
        assert_eq!(pr(json!("10,$"), 100).expect("parse"), Some((10, 100)));
        assert_eq!(pr(json!("$"), 100).expect("parse"), Some((100, 100)));
        assert_eq!(pr(json!("1-2"), 100).expect("parse"), Some((1, 2)));
        assert_eq!(pr(json!("-"), 100).expect("parse"), None);
    }

    #[test]
    fn compact_cmd_param_preview_truncates_with_line_hint() {
        let mut raw = String::new();
        for i in 0..120 {
            raw.push_str(format!("line-{i:04}\n").as_str());
        }
        let preview = compact_cmd_param_preview(&raw);
        assert!(preview.contains("...(total 120 lines)..."));
        assert!(preview.contains("line-0000\\nline-0001\\n"));
        assert!(preview.contains("line-0118\\nline-0119\\n"));
    }

    #[test]
    fn compact_cmd_param_preview_keeps_short_text() {
        let preview = compact_cmd_param_preview("hello\nworld");
        assert_eq!(preview, "hello\\nworld");
    }

    #[test]
    fn build_read_result_cmd_line_uses_compact_preview_for_first_chunk() {
        let mut chunk = String::new();
        for _ in 0..80 {
            chunk.push_str("line-x\n");
        }
        let cmd = build_read_result_cmd_line("demo.txt", Some(&chunk), Some(&json!("1-5")));
        assert!(cmd.contains("read_file demo.txt first_chunk=\""));
        assert!(cmd.contains(" range=1-5"));
        assert!(cmd.contains("...(total 80 lines)..."));
    }

    #[test]
    fn write_file_summary_omits_content_block() {
        let tool = WriteFileTool::new(
            FileToolConfig::new("/tmp"),
            Arc::new(NoopFileWriteAudit::default()),
        );
        let summary = tool.build_summary(&WriteFileOutput {
            cyfs_url: None,
            created: true,
            changed: true,
            bytes_written: 12,
            line_count: 2,
            file_path: "demo.txt".to_string(),
            operation: "create".to_string(),
            content_preview: "secret\nbody".to_string(),
            content_len: 12,
            bytes_after: 12,
        });

        assert_eq!(summary, "created demo.txt, wrote 12 bytes across 2 lines");
        assert!(!summary.contains("```content"));
        assert!(!summary.contains("secret"));
    }

    #[tokio::test]
    async fn edit_file_replaces_unique_old_string() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("demo.txt");
        fs::write(&path, "alpha\nbeta\ngamma\n").await.unwrap();
        let tool = EditFileTool::new(
            FileToolConfig::new(dir.path()),
            Arc::new(NoopFileWriteAudit::default()),
        );
        let session = test_session();
        let ctx = ToolCtx::new(&session);

        let output = tool
            .execute(
                &ctx,
                EditFileArgs {
                    path: "demo.txt".to_string(),
                    old_string: "beta".to_string(),
                    new_string: "delta".to_string(),
                },
            )
            .await
            .unwrap();

        assert!(output.changed);
        assert_eq!(output.line_no, Some(2));
        assert_eq!(
            fs::read_to_string(&path).await.unwrap(),
            "alpha\ndelta\ngamma\n"
        );
    }

    #[tokio::test]
    async fn write_file_refuses_new_names_other_systems_cannot_store() {
        let dir = tempdir().unwrap();
        let tool = WriteFileTool::new(
            FileToolConfig::new(dir.path()),
            Arc::new(NoopFileWriteAudit::default()),
        );
        let session = test_session();
        let ctx = ToolCtx::new(&session);
        let write = |path: &str| WriteFileArgs {
            path: path.to_string(),
            content: "x\n".to_string(),
            mode: None,
        };

        let Err(err) = tool.execute(&ctx, write("aux.txt")).await else {
            panic!("aux.txt was created");
        };
        assert!(matches!(err, AgentToolError::InvalidArgs(_)), "{err}");
        let text = err.to_string();
        assert!(text.contains("`aux.txt`") && text.contains("R4"), "{text}");
        assert!(
            text.contains("device name") && text.contains("choose another name"),
            "{text}"
        );
        assert!(!dir.path().join("aux.txt").exists());

        let Err(err) = tool.execute(&ctx, write("plans/q4:draft/notes.md")).await else {
            panic!("q4:draft was created");
        };
        let text = err.to_string();
        assert!(text.contains("`q4:draft`") && text.contains("R2"), "{text}");
        assert!(!dir.path().join("plans").exists());

        let out = tool
            .execute(&ctx, write("报告/会議 メモ.md"))
            .await
            .unwrap();
        assert!(out.created);

        // A file that already has such a name is still written.
        #[cfg(unix)]
        {
            fs::write(dir.path().join("a:b.txt"), "old\n")
                .await
                .unwrap();
            let out = tool.execute(&ctx, write("a:b.txt")).await.unwrap();
            assert!(!out.created);
            assert_eq!(
                fs::read_to_string(dir.path().join("a:b.txt"))
                    .await
                    .unwrap(),
                "x\n"
            );
        }
    }

    #[tokio::test]
    async fn edit_file_rejects_multiple_old_string_matches() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("demo.txt"), "same\nsame\n")
            .await
            .unwrap();
        let tool = EditFileTool::new(
            FileToolConfig::new(dir.path()),
            Arc::new(NoopFileWriteAudit::default()),
        );
        let session = test_session();
        let ctx = ToolCtx::new(&session);

        let err = tool
            .execute(
                &ctx,
                EditFileArgs {
                    path: "demo.txt".to_string(),
                    old_string: "same".to_string(),
                    new_string: "other".to_string(),
                },
            )
            .await
            .unwrap_err();

        assert!(err.to_string().contains("match exactly once"));
    }

    #[tokio::test]
    async fn read_file_refuses_binary_files() {
        let dir = tempdir().unwrap();
        let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x05\x00".repeat(64);
        fs::write(dir.path().join("shot.png"), &png).await.unwrap();
        fs::write(dir.path().join("notes.txt"), "中文\nline\n").await.unwrap();
        let tool = ReadFileTool::new(FileToolConfig::new(dir.path()));
        let session = test_session();
        let ctx = ToolCtx::new(&session);
        let read = |path: &str| ReadFileArgs {
            path: path.to_string(),
            range: None,
            first_chunk: None,
        };

        let Err(err) = tool.execute(&ctx, read("shot.png")).await else {
            panic!("a binary file was read as text");
        };
        assert!(matches!(err, AgentToolError::InvalidArgs(_)), "{err}");
        assert!(err.to_string().contains("binary file"), "{err}");
        assert!(err.to_string().contains("llm_understand_media"), "{err}");

        let out = tool.execute(&ctx, read("notes.txt")).await.unwrap();
        assert_eq!(out.content, "中文\nline\n");
    }

    #[tokio::test]
    async fn edit_file_rejects_equal_new_string() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("demo.txt"), "same\n")
            .await
            .unwrap();
        let tool = EditFileTool::new(
            FileToolConfig::new(dir.path()),
            Arc::new(NoopFileWriteAudit::default()),
        );
        let session = test_session();
        let ctx = ToolCtx::new(&session);

        let err = tool
            .execute(
                &ctx,
                EditFileArgs {
                    path: "demo.txt".to_string(),
                    old_string: "same".to_string(),
                    new_string: "same".to_string(),
                },
            )
            .await
            .unwrap_err();

        assert!(err.to_string().contains("must be different"));
    }

    #[test]
    fn parse_line_range_json_formats() {
        assert_eq!(
            pr(json!({"start": 10, "end": 20}), 100).expect("parse"),
            Some((10, 20))
        );
        assert_eq!(
            pr(json!({"start": 10}), 100).expect("parse"),
            Some((10, 10))
        );
        assert_eq!(
            pr(json!({"start": -5}), 100).expect("parse"),
            Some((96, 100))
        );
        assert_eq!(
            pr(json!({"start": 10, "count": 5}), 100).expect("parse"),
            Some((10, 14))
        );
        assert_eq!(pr(json!([10, 20]), 100).expect("parse"), Some((10, 20)));
        assert_eq!(pr(json!([10]), 100).expect("parse"), Some((10, 10)));
        assert_eq!(pr(json!(10), 100).expect("parse"), Some((10, 10)));
    }

    #[test]
    fn parse_line_range_errors_on_invalid_forms() {
        assert!(pr(json!("0"), 10).is_err());
        assert!(pr(json!("10,+0"), 10).is_err());
        assert!(pr(json!({"start": 1, "end": 2, "count": 3}), 10).is_err());
        assert!(pr(json!({"count": 3}), 10).is_err());
        assert!(pr(json!([1, 2, 3]), 10).is_err());
    }
}
