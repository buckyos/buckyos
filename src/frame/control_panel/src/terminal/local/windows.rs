use super::{Action, Session};
use std::env;
use std::ffi::OsStr;
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Mutex;
use std::time::Duration;
use windows_sys::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Console::{SetConsoleCtrlHandler, COORD, HPCON};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
    InitializeProcThreadAttributeList, ResumeThread, TerminateProcess, UpdateProcThreadAttribute,
    WaitForSingleObject, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
    EXTENDED_STARTUPINFO_PRESENT, PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
    STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

type Proc = unsafe extern "system" fn() -> isize;
type Create = unsafe extern "system" fn(COORD, HANDLE, HANDLE, u32, *mut HPCON) -> i32;
type Resize = unsafe extern "system" fn(HPCON, COORD) -> i32;
type Close = unsafe extern "system" fn(HPCON);

struct Api {
    create: Create,
    resize: Resize,
    close: Close,
}

fn api() -> Option<Api> {
    unsafe {
        let kernel = GetModuleHandleW(windows_sys::core::w!("kernel32.dll"));
        if kernel.is_null() {
            return None;
        }
        let create = GetProcAddress(kernel, c"CreatePseudoConsole".as_ptr().cast())?;
        let resize = GetProcAddress(kernel, c"ResizePseudoConsole".as_ptr().cast())?;
        let close = GetProcAddress(kernel, c"ClosePseudoConsole".as_ptr().cast())?;
        Some(Api {
            create: std::mem::transmute::<Proc, Create>(create),
            resize: std::mem::transmute::<Proc, Resize>(resize),
            close: std::mem::transmute::<Proc, Close>(close),
        })
    }
}

#[derive(PartialEq)]
pub(super) struct Identity {
    home: PathBuf,
    session: u32,
}

pub(super) fn identity() -> Option<Identity> {
    let mut session = 0;
    let home = PathBuf::from(env::var_os("USERPROFILE")?);
    if unsafe { ProcessIdToSessionId(std::process::id(), &mut session) } == 0
        || session == 0
        || !home.is_absolute()
        || !home.is_dir()
    {
        return None;
    }
    Some(Identity { home, session })
}

pub(super) fn supported() -> bool {
    api().is_some() && shells().next().is_some()
}

fn size(cols: u16, rows: u16) -> COORD {
    COORD {
        X: cols as i16,
        Y: rows as i16,
    }
}

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain([0]).collect()
}

fn environment() -> Vec<u16> {
    let mut block = Vec::new();
    for key in [
        "ALLUSERSPROFILE",
        "APPDATA",
        "CommonProgramFiles",
        "CommonProgramFiles(x86)",
        "CommonProgramW6432",
        "COMPUTERNAME",
        "ComSpec",
        "HOMEDRIVE",
        "HOMEPATH",
        "LOCALAPPDATA",
        "NUMBER_OF_PROCESSORS",
        "OS",
        "Path",
        "PATHEXT",
        "PROCESSOR_ARCHITECTURE",
        "PROCESSOR_IDENTIFIER",
        "ProgramData",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "PSModulePath",
        "PUBLIC",
        "SystemDrive",
        "SystemRoot",
        "TEMP",
        "TMP",
        "USERDOMAIN",
        "USERNAME",
        "USERPROFILE",
        "windir",
    ] {
        if let Some(value) = env::var_os(key) {
            block.extend(key.encode_utf16());
            block.push('=' as u16);
            block.extend(wide(&value));
        }
    }
    block.push(0);
    block
}

fn shells() -> impl Iterator<Item = PathBuf> {
    let mut candidates = Vec::new();
    if let Some(path) = env::var_os("PATH") {
        candidates.extend(env::split_paths(&path).map(|dir| dir.join("pwsh.exe")));
    }
    if let Some(dir) = env::var_os("ProgramFiles") {
        candidates.push(PathBuf::from(dir).join(r"PowerShell\7\pwsh.exe"));
    }
    let root = env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    candidates.push(PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
    candidates
        .into_iter()
        .filter(|path| path.is_absolute() && path.is_file())
}

struct Console {
    handle: HPCON,
    api: Api,
}

impl Drop for Console {
    fn drop(&mut self) {
        unsafe { (self.api.close)(self.handle) }
    }
}

struct Job(OwnedHandle);

impl Drop for Job {
    fn drop(&mut self) {
        unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) };
    }
}

fn create_process(console: HPCON, home: &Path, job: &Job) -> io::Result<OwnedHandle> {
    unsafe {
        let mut bytes = 0;
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut bytes);
        let mut list = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let attrs = list.as_mut_ptr().cast();
        if InitializeProcThreadAttributeList(attrs, 1, 0, &mut bytes) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.lpAttributeList = attrs;
        let mut process = PROCESS_INFORMATION::default();
        SetConsoleCtrlHandler(None, 0);
        let env = environment();
        let dir = wide(home.as_os_str());
        let launched = UpdateProcThreadAttribute(
            attrs,
            0,
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
            console as _,
            size_of::<HPCON>(),
            null_mut(),
            null(),
        ) != 0
            && shells().any(|shell| {
                let program = wide(shell.as_os_str());
                let mut cmd = std::ffi::OsString::from("\"");
                cmd.push(&shell);
                cmd.push("\" -NoLogo");
                CreateProcessW(
                    program.as_ptr(),
                    wide(&cmd).as_mut_ptr(),
                    null(),
                    null(),
                    0,
                    EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED,
                    env.as_ptr().cast(),
                    dir.as_ptr(),
                    &startup.StartupInfo,
                    &mut process,
                ) != 0
            });
        let err = io::Error::last_os_error();
        DeleteProcThreadAttributeList(attrs);
        if !launched {
            return Err(err);
        }
        let child = OwnedHandle::from_raw_handle(process.hProcess);
        let thread = OwnedHandle::from_raw_handle(process.hThread);
        if AssignProcessToJobObject(job.0.as_raw_handle(), child.as_raw_handle()) == 0
            || ResumeThread(thread.as_raw_handle()) == u32::MAX
        {
            let err = io::Error::last_os_error();
            TerminateProcess(child.as_raw_handle(), 1);
            return Err(err);
        }
        Ok(child)
    }
}

pub(super) struct Pty {
    job: Job,
    process: OwnedHandle,
    input: PipeWriter,
    output: PipeReader,
    console: Console,
}

impl Pty {
    pub(super) fn spawn(user: &Identity, cols: u16, rows: u16) -> io::Result<Self> {
        let api = api().ok_or(io::ErrorKind::Unsupported)?;
        let (stdin, input) = io::pipe()?;
        let (output, stdout) = io::pipe()?;
        let mut handle = 0;
        let hr = unsafe {
            (api.create)(
                size(cols, rows),
                stdin.as_raw_handle(),
                stdout.as_raw_handle(),
                0,
                &mut handle,
            )
        };
        if hr < 0 {
            return Err(io::Error::from_raw_os_error(hr));
        }
        let console = Console { handle, api };
        let job = unsafe { CreateJobObjectW(null(), null()) };
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = Job(unsafe { OwnedHandle::from_raw_handle(job) });
        let process = create_process(handle, &user.home, &job)?;
        Ok(Self {
            job,
            process,
            input,
            output,
            console,
        })
    }

    pub(super) fn run(self, actions: Receiver<Action>, session: &Session) {
        let Self {
            job,
            process,
            mut input,
            mut output,
            console,
        } = self;
        let console = Mutex::new(Some(console));
        let code = std::thread::scope(|scope| {
            scope.spawn(move || {
                let mut buf = [0; 16 * 1024];
                while let Ok(n) = output.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    session.append(&buf[..n]);
                }
            });
            let shared = &console;
            scope.spawn(move || {
                while !session.terminating() {
                    match actions.recv_timeout(Duration::from_millis(25)) {
                        Ok(Action::Input(bytes)) => {
                            if input.write_all(&bytes).is_err() {
                                break;
                            }
                        }
                        Ok(Action::Resize(cols, rows)) => {
                            if let Some(c) = shared.lock().unwrap().as_ref() {
                                if unsafe { (c.api.resize)(c.handle, size(cols, rows)) } >= 0 {
                                    session.resize(cols, rows);
                                }
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            });
            let result = loop {
                let result = unsafe { WaitForSingleObject(process.as_raw_handle(), 30) };
                if result != WAIT_TIMEOUT {
                    break result;
                }
                if session.terminating() {
                    unsafe { TerminateJobObject(job.0.as_raw_handle(), 1) };
                }
            };
            let mut status = 0;
            let ok = result == WAIT_OBJECT_0
                && unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut status) } != 0;
            session
                .stop
                .store(true, std::sync::atomic::Ordering::Release);
            drop(job);
            drop(console.lock().unwrap().take());
            ok.then_some(status as i32)
        });
        session.finish(code);
    }
}

#[cfg(test)]
mod tests {
    use super::super::Local;
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};
    use std::time::Instant;
    use windows_sys::Win32::System::Console::{SetStdHandle, STD_INPUT_HANDLE};

    #[tokio::test]
    #[ignore = "requires Windows Desktop running as an interactive user"]
    async fn conpty_keeps_powershell_and_exits_with_status() {
        let nul = std::fs::File::open("NUL").unwrap();
        unsafe {
            assert_ne!(SetStdHandle(STD_INPUT_HANDLE, nul.as_raw_handle()), 0);
            assert_ne!(SetConsoleCtrlHandler(None, 1), 0);
        }
        let shell = Local::spawn(100, 30).unwrap();
        let start = Instant::now();
        let wait = async |marker: &str| loop {
            let snap = shell.snapshot(None, false).await;
            let data = STANDARD.decode(snap["data"].as_str().unwrap()).unwrap();
            if String::from_utf8_lossy(&data).contains(marker) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(30));
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        wait("PS ").await;
        shell
            .input(b"$old=$PID; Write-Host ('started-' + 'ok')\r")
            .unwrap();
        wait("started-ok").await;
        shell
            .input(b"Write-Host ('sleep' + 'ing'); Start-Sleep 60\r")
            .unwrap();
        wait("sleeping").await;
        shell.input(b"\x03").unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        shell.resize(110, 40).unwrap();
        shell
            .input(b"Write-Host ('same-' + ($old -eq $PID)); exit 7\r")
            .unwrap();
        wait("same-True").await;
        while !shell.exited() {
            assert!(start.elapsed() < Duration::from_secs(30));
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(shell.snapshot(None, false).await["exit_code"], 7);
    }
}
