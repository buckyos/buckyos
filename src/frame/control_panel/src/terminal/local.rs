#[cfg(unix)]
#[path = "local/unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "local/windows.rs"]
mod platform;
mod screen;

use screen::Screen;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::Notify;

pub(super) fn available() -> Result<(), &'static str> {
    platform::identity().ok_or("host_account")?;
    #[cfg(windows)]
    if !platform::supported() {
        return Err("unavailable");
    }
    Ok(())
}

fn validate_size(cols: u16, rows: u16) -> Result<(), &'static str> {
    if (2..=400).contains(&cols) && (2..=200).contains(&rows) {
        Ok(())
    } else {
        Err("unavailable")
    }
}

enum Action {
    Input(Vec<u8>),
    Resize(u16, u16),
}

struct Session {
    screen: Mutex<Screen>,
    exit: Mutex<Option<(u64, Option<i32>)>>,
    changed: Notify,
    actions: SyncSender<Action>,
    stop: AtomicBool,
}

impl Session {
    fn append(&self, bytes: &[u8]) {
        self.screen.lock().unwrap().append(bytes);
        self.changed.notify_waiters();
    }

    fn resize(&self, cols: u16, rows: u16) {
        self.screen.lock().unwrap().resize(cols, rows);
        self.changed.notify_waiters();
    }

    fn terminating(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    fn finish(&self, code: Option<i32>) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        *self.exit.lock().unwrap() = Some((now, code));
        self.changed.notify_waiters();
    }

    fn snapshot(&self, after: Option<u64>) -> Value {
        let screen = self.screen.lock().unwrap();
        let exit = *self.exit.lock().unwrap();
        let mut value = screen.snapshot(after);
        if let Some((time, code)) = exit {
            value["state"] = json!("exited");
            value["exit_time"] = json!(time);
            value["exit_code"] = json!(code);
        } else {
            value["state"] = json!("running");
        }
        value
    }
}

pub(super) struct Local {
    user: platform::Identity,
    session: Arc<Session>,
}

impl Local {
    pub(super) fn spawn(cols: u16, rows: u16) -> Result<Self, &'static str> {
        let user = platform::identity().ok_or("host_account")?;
        Self::start(user, cols, rows)
    }

    fn start(user: platform::Identity, cols: u16, rows: u16) -> Result<Self, &'static str> {
        validate_size(cols, rows)?;
        let pty = platform::Pty::spawn(&user, cols, rows).map_err(|_| "unavailable")?;
        let (actions, receiver) = sync_channel(64);
        let session = Arc::new(Session {
            screen: Mutex::new(Screen::new(cols, rows)),
            exit: Mutex::new(None),
            changed: Notify::new(),
            actions,
            stop: AtomicBool::new(false),
        });
        let worker = session.clone();
        std::thread::Builder::new()
            .name("terminal-pty".into())
            .spawn(move || pty.run(receiver, &worker))
            .map_err(|_| "unavailable")?;
        Ok(Self { user, session })
    }

    pub(super) fn authorized(&self) -> bool {
        platform::identity().as_ref() == Some(&self.user)
    }

    pub(super) fn exited(&self) -> bool {
        self.session.exit.lock().unwrap().is_some()
    }

    fn submit(&self, action: Action) -> Result<(), &'static str> {
        if self.session.terminating() || self.exited() {
            return Err("unavailable");
        }
        self.session
            .actions
            .try_send(action)
            .map_err(|err| match err {
                TrySendError::Full(_) => "busy",
                TrySendError::Disconnected(_) => "unavailable",
            })
    }

    pub(super) fn input(&self, bytes: &[u8]) -> Result<(), &'static str> {
        if bytes.len() > 64 * 1024 {
            return Err("busy");
        }
        self.submit(Action::Input(bytes.to_vec()))
    }

    pub(super) fn resize(&self, cols: u16, rows: u16) -> Result<(), &'static str> {
        validate_size(cols, rows)?;
        self.submit(Action::Resize(cols, rows))
    }

    pub(super) fn terminate(&self) -> Result<(), &'static str> {
        self.session.stop.store(true, Ordering::Release);
        Ok(())
    }

    pub(super) async fn snapshot(&self, after: Option<u64>, wait: bool) -> Value {
        if wait {
            let next = self.session.changed.notified();
            let current = self.session.screen.lock().unwrap().cursor();
            if after == Some(current) && !self.exited() {
                let _ = tokio::time::timeout(Duration::from_secs(1), next).await;
            }
        }
        self.session.snapshot(after)
    }
}

impl Drop for Local {
    fn drop(&mut self) {
        let _ = self.terminate();
    }
}

#[cfg(all(unix, test))]
pub(super) mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};
    use std::path::Path;
    use std::time::Instant;

    pub(in crate::terminal) fn local() -> Local {
        Local::start(platform::test_identity(std::env::temp_dir()), 96, 24).unwrap()
    }

    fn content(snapshot: &Value) -> String {
        let raw = STANDARD.decode(snapshot["data"].as_str().unwrap()).unwrap();
        String::from_utf8_lossy(&raw).into_owned()
    }

    async fn until(session: &Local, check: impl Fn(&Value) -> bool) -> Value {
        let start = Instant::now();
        loop {
            let snapshot = session.snapshot(None, false).await;
            if check(&snapshot) {
                return snapshot;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "timed out waiting for PTY"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    #[ignore = "90-second disconnect acceptance test"]
    async fn detached_for_ninety_seconds_replays_sixty_lines_once() {
        let shell = local();
        let before = shell.snapshot(None, false).await;
        shell.input(b"i=1; while [ $i -le 60 ]; do printf '@line=%s@\\n' $i; i=$((i+1)); sleep 1; done; printf '@done=%s@\\n' $i\r").unwrap();
        tokio::time::sleep(Duration::from_secs(90)).await;
        for after in [None, before["cursor"].as_u64()] {
            let snap = shell.snapshot(after, false).await;
            let data = content(&snap);
            let numbers: Vec<_> = data
                .split("@line=")
                .skip(1)
                .filter_map(|line| line.split_once('@')?.0.parse::<usize>().ok())
                .collect();
            assert_eq!(numbers, (1..=60).collect::<Vec<_>>());
            assert!(data.contains("@done=61@"));
            assert_eq!(snap["state"], "running");
            assert!(content(&shell.snapshot(snap["cursor"].as_u64(), false).await).is_empty());
        }
        shell.input(b"exit\r").unwrap();
        until(&shell, |v| v["state"] == "exited").await;
    }

    #[tokio::test]
    async fn independent_pty_continues_while_detached_and_exits() {
        let a = local();
        let b = local();
        a.input(b"export TESTVAR=first; cd /; (sleep 0.1; printf 'out-%s\\n' $TESTVAR)\r")
            .unwrap();
        b.input(b"printf 'out-%s\\n' ${TESTVAR:-second}\r").unwrap();
        let snap = until(&b, |v| content(v).contains("out-second")).await;
        assert!(!content(&snap).contains("out-first"));
        let first = until(&a, |v| content(v).contains("out-first")).await;
        a.input(b"printf 'loc-%s-%s\\n' $TESTVAR $PWD; exit 7\r")
            .unwrap();
        let exited = until(&a, |v| v["state"] == "exited").await;
        assert!(content(&exited).contains("loc-first-/"));
        assert_eq!(exited["exit_code"], 7);
        assert!(exited["exit_time"].as_u64().unwrap() > 0);
        assert!(a.exited());
        assert!(a.input(b"x").is_err());
        let delta = a.snapshot(first["cursor"].as_u64(), false).await;
        assert!(content(&delta).contains("loc-first-/"));
        assert!(!content(&delta).contains("out-first"));
        assert!(!b.exited());
        b.terminate().unwrap();
        b.terminate().unwrap();
        until(&b, |v| v["state"] == "exited").await;
    }

    #[tokio::test]
    async fn ctrl_c_interrupts_foreground_and_resize_reaches_tty() {
        let local = local();
        assert!(local.resize(0, 24).is_err());
        assert!(local.input(&vec![0; 65537]).is_err());
        local.resize(101, 31).unwrap();
        local.input(b"stty size; sleep 30\r").unwrap();
        until(&local, |v| content(v).contains("31 101")).await;
        local.input(b"\x03").unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        local.input(b"printf 'alive-%s\\n' ok\r").unwrap();
        until(&local, |v| content(v).contains("alive-ok")).await;
    }

    #[tokio::test]
    async fn vim_keeps_unsaved_utf8_buffer_across_snapshots_and_resize() {
        if !Path::new("/usr/bin/vim").is_file() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("terminal-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let local = Local::start(platform::test_identity(dir.clone()), 96, 24).unwrap();
        local
            .input(b"/usr/bin/vim -Nu NONE -n -i NONE -c 'set encoding=utf-8 showmode' notes.txt; exit\r")
            .unwrap();
        until(&local, |v| content(v).contains("[New")).await;
        local.input("i编译".as_bytes()).unwrap();
        let snapshot = until(&local, |v| {
            content(v).contains("INSERT") && content(v).contains("编译")
        })
        .await;
        let mut replay = vt100::Parser::new(24, 96, 0);
        replay.process(&STANDARD.decode(snapshot["data"].as_str().unwrap()).unwrap());
        assert!(replay.screen().alternate_screen());
        assert_eq!(replay.screen().cursor_position(), (0, 4));
        assert!(replay.screen().contents().contains("编译"));
        assert!(!dir.join("notes.txt").exists());
        local.resize(112, 35).unwrap();
        until(&local, |v| v["cols"] == 112 && content(v).contains("编译")).await;
        local.input("完成\x1b:wq\r".as_bytes()).unwrap();
        until(&local, |v| v["state"] == "exited").await;
        let saved = std::fs::read_to_string(dir.join("notes.txt")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(saved, "编译完成\n");
    }
}
