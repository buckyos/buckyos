//! The Agent's own tools (`<agent_root>/tools/<name>`) on the machines assigned to it.
//!
//! A session of the private runtime has `tools/` on its PATH. A program a macro starts runs through a machine's Node
//! Executor, where that directory is not: the tool is brought to `<node agent dir>/tools/` first and started from there.
//! Only a script can go along: its `#!` line says what runs it, and that is looked up on the machine. What the script needs
//! besides is beside it in `tools/.<name>/` and goes with it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use agent_tool::runtime::files::{LocalFileBackend, RuntimeFiles};
use buckyos_api::{ExecutorError, ExecutorErrorCode};
use serde::{Deserialize, Serialize};

use crate::error::OpenDanError;
use crate::protocol::PRIVATE_RUNTIME;
use crate::runtime::target_join;
use crate::transfer::{copy_between, CopyRequest, Endpoint, Refused, Side, TransferState};

pub(crate) const TOOLS_DIR: &str = "tools";
const MAX_FILES: usize = 200;
const MAX_BYTES: u64 = 16 * 1024 * 1024;
/// Where a script may say its interpreter is: a place every machine has, not one of the Agent's own environment.
const SHARED_BINS: [&str; 3] = ["/usr/bin/", "/bin/", "/usr/local/bin/"];

/// The words that start the Agent's script `name` on a machine, up to the path of the script. `None`: the Agent has no such
/// script.
pub(crate) fn interpreter(tools: &Path, name: &str, windows: bool, buckyos_root: Option<&str>) -> Option<Vec<String>> {
    let plain = !name.starts_with('.') && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+'));
    let path = tools.join(name);
    if !plain || !path.is_file() {
        return None;
    }
    let words = std::fs::read(&path).ok().and_then(|data| shebang(&data));
    let Some(mut words) = words else {
        log::warn!("{} stays on this machine: it has no #! line another machine could run it by", path.display());
        return None;
    };
    if windows {
        words[0] = windows_program(&words[0], buckyos_root);
    }
    Some(words)
}

/// `#!/usr/bin/env -S deno run -A` as `deno run -A`.
fn shebang(data: &[u8]) -> Option<Vec<String>> {
    let line = data.strip_prefix(b"#!")?.split(|b| *b == b'\n').next()?;
    let mut words = std::str::from_utf8(line).ok()?.split_whitespace().peekable();
    let program = words.next()?;
    let mut name = SHARED_BINS.iter().find_map(|dir| program.strip_prefix(dir)).filter(|n| !n.contains('/'))?;
    if name == "env" {
        words.next_if_eq(&"-S");
        name = words.next()?;
    }
    (!name.is_empty() && !name.contains(['/', '='])).then(|| std::iter::once(name).chain(words).map(str::to_string).collect())
}

/// A program by the name scripts call it, as Windows can start it: only an `.exe` starts by its name, and the extension
/// tools of BuckyOS are `.cmd` launchers on the PATH with the program behind them.
fn windows_program(name: &str, buckyos_root: Option<&str>) -> String {
    let name = if name == "python3" { "python" } else { name };
    match buckyos_root.filter(|_| ["python", "deno", "uv", "node"].contains(&name)) {
        Some(root) => target_join(root, &["tools", "store", "ext-core", name, &format!("{name}.exe")]),
        None => name.into(),
    }
}

/// The files of a tool below `tools`, the script last: it is not there before what it needs.
fn files_of(tools: &Path, name: &str) -> Result<Vec<String>, OpenDanError> {
    let mut found = Vec::new();
    let mut bytes = 0;
    let mut pending = vec![format!(".{name}")];
    while let Some(dir) = pending.pop() {
        let path = tools.join(&dir);
        let Ok(entries) = std::fs::read_dir(&path) else { continue };
        for entry in entries {
            let entry = entry.map_err(|e| OpenDanError::io(&path, e))?;
            let rel = format!("{dir}/{}", entry.file_name().to_string_lossy());
            let kind = entry.file_type().map_err(|e| OpenDanError::io(&path, e))?;
            if kind.is_dir() {
                pending.push(rel);
            } else if kind.is_file() {
                bytes += entry.metadata().map_err(|e| OpenDanError::io(&path, e))?.len();
                found.push(rel);
            }
            if found.len() + pending.len() > MAX_FILES || bytes > MAX_BYTES {
                return Err(OpenDanError::InvalidArgument(format!("{} holds more than {MAX_FILES} files or {MAX_BYTES} bytes", tools.join(format!(".{name}")).display())));
            }
        }
    }
    found.sort();
    found.push(name.into());
    Ok(found)
}

/// Brings the tool `name` to `dir` of the machine `id`, as far as it is not there already. `records` and `scope` are of the
/// run that needs it.
pub(crate) async fn place<F>(tools: &Path, name: &str, id: &str, files: &F, dir: &str, records: &Path, scope: &str) -> Result<(), Refused>
where
    F: RuntimeFiles + Clone + 'static,
{
    for rel in files_of(tools, name)? {
        let local = tools.join(&rel).display().to_string();
        let to = target_join(dir, &rel.split('/').collect::<Vec<_>>());
        let at = |what: &str, e: ExecutorError| Refused { code: Some(e.code), error: OpenDanError::Bind(format!("{what}: {}", e.message)) };
        let ours = LocalFileBackend.stat(&local, true).await.map_err(|e| at(&local, e))?;
        let there = files.stat(&to, true).await.map_err(|e| at(&to, e))?;
        if ours.hash.is_some() && ours.hash == there.hash {
            continue;
        }
        let end = |runtime: &str, path: &str| Endpoint { runtime: runtime.into(), path: path.into() };
        let copy = CopyRequest { from: end(PRIVATE_RUNTIME, &local), to: end(id, &to), replace: true, call_id: None };
        let dst = Side::on_node(id, &to, to.clone(), Box::new(files.clone()));
        let done = copy_between(records, scope, Side::here(&local), dst, &copy, None, None).await?;
        if done.state != TransferState::Committed {
            return Err(Refused { code: done.code, error: OpenDanError::Bind(done.error.unwrap_or_default()) });
        }
    }
    Ok(())
}

/// What macros did with the commands this Agent has a part in: its own tools, and programs a machine does not have. The self
/// improvement Goal looks after the tools by it. A record that cannot be read is begun anew.
pub const MACRO_TOOLS: &str = "state/macro_tools.json";
const COMMANDS_KEPT: usize = 64;
const FAILURES_KEPT: usize = 20;
const SAID_MAX: usize = 2000;

#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct MacroTools {
    pub commands: BTreeMap<String, MacroTool>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct MacroTool {
    /// The Agent had a tool of this name the last time.
    pub own: bool,
    /// How often a macro asked for it, failures included.
    pub uses: u64,
    pub last_at_ms: u64,
    pub failures: Vec<MacroFailure>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct MacroFailure {
    pub at_ms: u64,
    pub workspace_id: String,
    pub run_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// `command`: it did not start, did not end in time or ended with an error. `macro`: it answered, and the macro threw.
    pub failed: String,
    /// The end of what it said.
    pub said: String,
}

pub(crate) struct MacroToolsFile {
    path: PathBuf,
    lock: Mutex<()>,
}

impl MacroToolsFile {
    pub fn new(agent_root: &Path) -> Self {
        Self { path: agent_root.join(MACRO_TOOLS), lock: Mutex::new(()) }
    }

    /// `asked`: a macro asked for the command, as opposed to what became of the macro after it.
    pub fn note(&self, name: &str, own: bool, asked: bool, failure: Option<MacroFailure>) {
        let _lock = self.lock.lock().unwrap();
        let mut all: MacroTools = crate::fsutil::read_json_opt(&self.path).ok().flatten().unwrap_or_default();
        let tool = all.commands.entry(name.into()).or_default();
        tool.own = own;
        tool.uses += u64::from(asked);
        tool.last_at_ms = crate::now_ms();
        if let Some(mut failure) = failure {
            let said = failure.said.trim();
            failure.said = said[said.floor_char_boundary(said.len().saturating_sub(SAID_MAX))..].into();
            tool.failures.push(failure);
            tool.failures.drain(..tool.failures.len().saturating_sub(FAILURES_KEPT));
        }
        while all.commands.len() > COMMANDS_KEPT {
            let oldest = all.commands.iter().min_by_key(|(_, t)| t.last_at_ms).map(|(n, _)| n.clone());
            all.commands.remove(&oldest.expect("there are some"));
        }
        if let Err(e) = crate::fsutil::atomic_replace_json(&self.path, &all) {
            log::warn!("{}: {e}", self.path.display());
        }
    }
}

/// Whether the machine turned the files away, rather than being out of reach.
pub(crate) fn turned_away(code: Option<ExecutorErrorCode>) -> bool {
    !matches!(code, Some(ExecutorErrorCode::Unavailable | ExecutorErrorCode::AuthExpired | ExecutorErrorCode::Busy))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn a_script_is_started_by_the_interpreter_of_the_machine() {
        let temp = tempfile::tempdir().unwrap();
        let tools = temp.path();
        for (name, line) in [
            ("py", "#!/usr/bin/env python3\r\nprint()"),
            ("ts", "#!/usr/bin/env -S deno run --allow-read\n"),
            ("script", "#!/usr/bin/env -S uv run --script\n"),
            ("sh", "#!/bin/sh\n"),
            ("perl", "#!/usr/bin/perl -w\n"),
            ("venv", "#!/home/agent/.venv/bin/python\n"),
            ("split", "#!/usr/bin/env -S\n"),
            ("text", "print()\n"),
            ("empty", ""),
        ] {
            write(&tools.join(name), line);
        }
        let start = |name: &str, windows, root| interpreter(tools, name, windows, root).map(|w| w.join(" "));
        assert_eq!(start("py", false, Some("/opt/buckyos")).as_deref(), Some("python3"));
        assert_eq!(start("ts", false, None).as_deref(), Some("deno run --allow-read"));
        assert_eq!(start("script", false, None).as_deref(), Some("uv run --script"));
        assert_eq!(start("sh", false, None).as_deref(), Some("sh"));
        assert_eq!(start("perl", false, None).as_deref(), Some("perl -w"));
        assert_eq!(start("py", true, Some(r"C:\buckyos")).as_deref(), Some(r"C:\buckyos\tools\store\ext-core\python\python.exe"));
        assert_eq!(start("ts", true, Some(r"C:\buckyos")).as_deref(), Some(r"C:\buckyos\tools\store\ext-core\deno\deno.exe run --allow-read"));
        assert_eq!(start("py", true, None).as_deref(), Some("python"));
        assert_eq!(start("perl", true, Some(r"C:\buckyos")).as_deref(), Some("perl -w"));
        for none in ["venv", "split", "text", "empty", "missing", "../py", r"..\py", ".", "", "a/b"] {
            assert_eq!(start(none, false, None), None, "{none}");
        }
    }

    #[derive(Clone)]
    struct Machine;

    #[async_trait::async_trait]
    impl RuntimeFiles for Machine {
        fn limits(&self) -> agent_tool::runtime::files::FileLimits {
            agent_tool::runtime::files::FileLimits { max_chunk_bytes: 8 }
        }
        async fn stat(&self, path: &str, hash: bool) -> Result<agent_tool::runtime::files::FileStat, ExecutorError> {
            LocalFileBackend.stat(path, hash).await
        }
        async fn read_range(&self, path: &str, offset: u64, length: u64) -> Result<agent_tool::runtime::files::RangeRead, ExecutorError> {
            LocalFileBackend.read_range(path, offset, length).await
        }
        async fn write_chunk(&self, path: &str, chunk: agent_tool::runtime::files::WriteChunk<'_>) -> Result<agent_tool::runtime::files::ChunkWritten, ExecutorError> {
            LocalFileBackend.write_chunk(path, chunk).await
        }
        async fn rename(&self, from: &str, to: &str, replace: bool) -> Result<(), ExecutorError> {
            LocalFileBackend.rename(from, to, replace).await
        }
        async fn remove(&self, path: &str) -> Result<bool, ExecutorError> {
            LocalFileBackend.remove(path).await
        }
    }

    #[tokio::test]
    async fn a_tool_is_brought_once_and_again_when_it_changed() {
        let temp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(temp.path()).unwrap();
        let (tools, there, records) = (root.join("agent/tools"), root.join("machine/tools"), root.join("records"));
        write(&tools.join("hello"), "#!/usr/bin/env python3\nprint('one')\n");
        write(&tools.join(".hello/data/words.txt"), "one two three");
        write(&tools.join("other"), "#!/bin/sh\n");
        let dir = there.display().to_string();
        let bring = || place(&tools, "hello", "host", &Machine, &dir, &records, "run_1");
        bring().await.map_err(|e| e.error).unwrap();
        let read = |rel: &str| std::fs::read_to_string(there.join(rel)).unwrap();
        assert_eq!((read("hello"), read(".hello/data/words.txt")), ("#!/usr/bin/env python3\nprint('one')\n".into(), "one two three".into()));
        assert!(!there.join("other").exists());
        let copies = || std::fs::read_dir(&records).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")).count();
        assert_eq!(copies(), 2);
        bring().await.map_err(|e| e.error).unwrap();
        assert_eq!(copies(), 2, "what is there already is not copied");
        write(&tools.join("hello"), "#!/usr/bin/env python3\nprint('two')\n");
        bring().await.map_err(|e| e.error).unwrap();
        assert!(read("hello").contains("two"));
        assert_eq!(std::fs::read_dir(&there).unwrap().count(), 2, "nothing unfinished is left");
    }

    #[test]
    fn the_record_keeps_the_latest_and_survives_a_broken_file() {
        let temp = tempfile::tempdir().unwrap();
        let file = MacroToolsFile::new(temp.path());
        write(&file.path, "{ half");
        let failure = |said: String| MacroFailure { at_ms: 1, workspace_id: "ws".into(), run_id: "run".into(), machine: None, failed: "command".into(), said };
        for i in 0..FAILURES_KEPT + 3 {
            file.note("tool", true, true, Some(failure(format!("{}失败 {i}\n", "长".repeat(SAID_MAX)))));
        }
        file.note("tool", true, false, None);
        let read = || crate::fsutil::read_json::<MacroTools>(&file.path).unwrap();
        let tool = &read().commands["tool"];
        assert_eq!((tool.own, tool.uses, tool.failures.len()), (true, FAILURES_KEPT as u64 + 3, FAILURES_KEPT));
        let last = &tool.failures.last().unwrap().said;
        assert!(last.ends_with(&format!("失败 {}", FAILURES_KEPT + 2)) && last.len() <= SAID_MAX + 3, "{last}");
        for i in 0..COMMANDS_KEPT {
            file.note(&format!("other-{i}"), false, true, None);
        }
        assert_eq!(read().commands.len(), COMMANDS_KEPT);
    }

    #[test]
    fn a_tool_with_too_much_beside_it_stays() {
        let temp = tempfile::tempdir().unwrap();
        for i in 0..=MAX_FILES {
            write(&temp.path().join(format!(".big/{i}")), "");
        }
        assert!(files_of(temp.path(), "big").is_err());
        assert_eq!(files_of(temp.path(), "small").unwrap(), ["small"]);
    }
}
