use super::{Action, Session};
use buckyos_api::node_control::OsUser;
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::ptr;
use std::sync::mpsc::{Receiver, TryRecvError};

#[derive(PartialEq)]
pub(super) struct Identity {
    uid: u32,
    gid: u32,
    name: String,
    home: PathBuf,
    shell: PathBuf,
}

fn account() -> Option<OsUser> {
    #[cfg(target_os = "linux")]
    {
        use buckyos_api::host_account::{HostAccountFile, HOST_ACCOUNT_FILE};
        let path = buckyos_kit::get_buckyos_system_etc_dir().join(HOST_ACCOUNT_FILE);
        let HostAccountFile::V1 { account } =
            serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        buckyos_api::node_control::lookup_os_user(&account)
    }
    #[cfg(not(target_os = "linux"))]
    {
        buckyos_api::node_control::current_os_user().filter(|user| user.uid != 0)
    }
}

pub(super) fn identity() -> Option<Identity> {
    let OsUser {
        name,
        uid,
        gid,
        home,
    } = account()?;
    let caller = unsafe { libc::geteuid() };
    if caller != unsafe { libc::getuid() }
        || unsafe { libc::getegid() != libc::getgid() }
        || (caller != 0 && (uid != caller || gid != unsafe { libc::getgid() }))
        || !home.is_absolute()
    {
        return None;
    }
    let name_c = CString::new(name.as_str()).ok()?;
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buf = [0; 16 * 1024];
    let mut found = ptr::null_mut();
    let rc = unsafe {
        libc::getpwnam_r(
            name_c.as_ptr(),
            &mut entry,
            buf.as_mut_ptr(),
            buf.len(),
            &mut found,
        )
    };
    if rc != 0
        || found.is_null()
        || entry.pw_shell.is_null()
        || entry.pw_uid != uid
        || entry.pw_gid != gid
    {
        return None;
    }
    let shell = PathBuf::from(unsafe { CStr::from_ptr(entry.pw_shell) }.to_str().ok()?);
    if !shell.is_absolute()
        || !shell.is_file()
        || shell.ends_with("nologin")
        || shell.ends_with("false")
    {
        return None;
    }
    Some(Identity {
        uid,
        gid,
        name,
        home,
        shell,
    })
}

fn size(cols: u16, rows: u16) -> libc::winsize {
    libc::winsize {
        ws_col: cols,
        ws_row: rows,
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

fn pty(cols: u16, rows: u16) -> io::Result<(File, File)> {
    let (mut master, mut slave) = (-1, -1);
    let mut dimensions = size(cols, rows);
    unsafe {
        if libc::openpty(
            &mut master,
            &mut slave,
            ptr::null_mut(),
            ptr::null_mut(),
            &raw mut dimensions,
        ) != 0
        {
            return Err(io::Error::last_os_error());
        }
        let pair = (File::from_raw_fd(master), File::from_raw_fd(slave));
        if libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC) < 0
            || libc::fcntl(slave, libc::F_SETFD, libc::FD_CLOEXEC) < 0
            || libc::fcntl(master, libc::F_SETFL, libc::O_NONBLOCK) < 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(pair)
    }
}

pub(super) struct Pty {
    child: Child,
    master: File,
}

impl Pty {
    pub(super) fn spawn(user: &Identity, cols: u16, rows: u16) -> io::Result<Self> {
        let (master, slave) = pty(cols, rows)?;
        let (uid, gid) = (user.uid, user.gid);
        let cwd = CString::new(user.home.as_os_str().as_bytes())?;
        let mut cmd = Command::new(&user.shell);
        cmd.arg("-i")
            .env_clear()
            .env("TERM", "xterm-256color")
            .env("COLORTERM", "truecolor")
            .env("HOME", &user.home)
            .env("SHELL", &user.shell)
            .env("USER", &user.name)
            .env("LOGNAME", &user.name)
            .env(
                "LANG",
                if cfg!(target_os = "macos") {
                    "en_US.UTF-8"
                } else {
                    "C.UTF-8"
                },
            )
            .env(
                "PATH",
                "/usr/local/bin:/usr/bin:/bin:/usr/local/sbin:/usr/sbin:/sbin",
            )
            .stdin(slave.try_clone()?)
            .stdout(slave.try_clone()?)
            .stderr(slave);
        unsafe {
            cmd.pre_exec(move || {
                if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
                #[cfg(target_os = "linux")]
                if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                    return Err(io::Error::last_os_error());
                }
                if libc::geteuid() == 0
                    && (libc::fchown(0, uid, gid) != 0
                        || libc::fchmod(0, 0o600) != 0
                        || libc::setgroups(1, &gid) != 0
                        || libc::setgid(gid) != 0
                        || libc::setuid(uid) != 0)
                {
                    return Err(io::Error::last_os_error());
                }
                if libc::getuid() != uid
                    || libc::geteuid() != uid
                    || libc::getgid() != gid
                    || libc::getegid() != gid
                {
                    return Err(io::Error::from_raw_os_error(libc::EPERM));
                }
                if libc::chdir(cwd.as_ptr()) != 0 {
                    return Err(io::Error::last_os_error());
                }
                for signal in [
                    libc::SIGINT,
                    libc::SIGHUP,
                    libc::SIGQUIT,
                    libc::SIGTERM,
                    libc::SIGCHLD,
                    libc::SIGTSTP,
                    libc::SIGTTIN,
                    libc::SIGTTOU,
                ] {
                    libc::signal(signal, libc::SIG_DFL);
                }
                close_inherited();
                Ok(())
            });
        }
        Ok(Self {
            master,
            child: cmd.spawn()?,
        })
    }

    fn drain(&mut self, session: &Session) {
        let mut buf = [0; 16 * 1024];
        for _ in 0..16 {
            match self.master.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => session.append(&buf[..n]),
            }
        }
    }

    pub(super) fn run(mut self, actions: Receiver<Action>, session: &Session) {
        let mut pending = Vec::new();
        let mut pos = 0;
        let fd = self.master.as_raw_fd();
        loop {
            self.drain(session);
            if let Ok(Some(status)) = self.child.try_wait() {
                self.drain(session);
                session.finish(status.code());
                return;
            }
            if session.terminating() {
                self.kill();
                let code = self.child.wait().ok().and_then(|status| status.code());
                self.drain(session);
                session.finish(code);
                return;
            }
            if pending.is_empty() {
                match actions.try_recv() {
                    Ok(Action::Resize(cols, rows)) => {
                        if unsafe { libc::ioctl(fd, libc::TIOCSWINSZ as _, &size(cols, rows)) } == 0
                        {
                            session.resize(cols, rows);
                        }
                        continue;
                    }
                    Ok(Action::Input(input)) => {
                        pending = input;
                        pos = 0;
                    }
                    Err(TryRecvError::Disconnected) => self.kill(),
                    Err(TryRecvError::Empty) => {}
                }
            }
            let mut events = libc::POLLIN;
            if !pending.is_empty() {
                match self.master.write(&pending[pos..]) {
                    Ok(n) if n > 0 => {
                        pos += n;
                        if pos == pending.len() {
                            pending.clear();
                        }
                        continue;
                    }
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => events |= libc::POLLOUT,
                    _ => pending.clear(),
                }
            }
            let mut event = libc::pollfd {
                fd,
                events,
                revents: 0,
            };
            unsafe { libc::poll(&mut event, 1, 12) };
            if event.revents & (libc::POLLHUP | libc::POLLERR) != 0 {
                std::thread::sleep(std::time::Duration::from_millis(12));
            }
        }
    }

    fn kill(&mut self) {
        let foreground = unsafe { libc::tcgetpgrp(self.master.as_raw_fd()) };
        let pid = self.child.id() as libc::pid_t;
        if foreground > 1 && unsafe { libc::getsid(foreground) } == pid {
            unsafe { libc::kill(-foreground, libc::SIGKILL) };
        }
        let _ = self.child.kill();
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            self.kill();
            let _ = self.child.wait();
        }
    }
}

unsafe fn close_inherited() {
    #[cfg(target_os = "linux")]
    if libc::syscall(
        libc::SYS_close_range,
        3u32,
        u32::MAX,
        libc::CLOSE_RANGE_CLOEXEC,
    ) == 0
    {
        return;
    }
    let mut limit: libc::rlimit = std::mem::zeroed();
    let max = if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) == 0 {
        limit.rlim_cur.min(1 << 20)
    } else {
        1 << 20
    };
    for fd in 3..max as libc::c_int {
        libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
    }
}

#[cfg(test)]
pub(super) fn test_identity(home: PathBuf) -> Identity {
    Identity {
        uid: unsafe { libc::geteuid() },
        gid: unsafe { libc::getegid() },
        name: "terminal-test".into(),
        home,
        shell: "/bin/sh".into(),
    }
}
