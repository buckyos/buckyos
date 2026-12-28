use super::{sqlite::Database, Reply};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio::time::timeout;

static CONNECTIONS: Semaphore = Semaphore::const_new(64);

pub(crate) const ARG: &str = "--app-rdb-worker";
const IO_TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Serialize, Deserialize)]
pub(super) enum Op {
    Open {
        file: PathBuf,
        version: u32,
        ddl: Option<String>,
        read_only: bool,
    },
    Begin,
    Commit,
    Rollback,
    Statement {
        query: bool,
        sql: String,
        params: Vec<Value>,
    },
}

pub(super) struct Worker {
    _permit: SemaphorePermit<'static>,
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Worker {
    pub(super) async fn open(
        path: &Path,
        version: u32,
        ddl: Option<String>,
        read_only: bool,
    ) -> Result<Self, String> {
        let permit = CONNECTIONS.try_acquire().map_err(|_| "connection_limit")?;
        let parent = path.parent().ok_or("partition_path_escape")?;
        let file = path.file_name().ok_or("partition_path_escape")?.into();
        if !read_only && ddl.is_some() {
            std::fs::create_dir_all(parent).map_err(|_| "rdb_unavailable")?;
        } else if !parent.is_dir() {
            return Err("schema_required".into());
        }
        let mut cmd = Command::new(std::env::current_exe().map_err(|_| "rdb_unavailable")?);
        cmd.current_dir(parent)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(not(test))]
        cmd.arg(ARG);
        #[cfg(test)]
        cmd.args(["--exact", "app_rdb::worker::child_process", "--nocapture"])
            .env("RDB_TEST_CHILD", "1");
        buckyos_api::hide_child_console_async(&mut cmd);
        let mut child = cmd.spawn().map_err(|_| "rdb_unavailable")?;
        let mut worker = Self {
            _permit: permit,
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
        };
        #[cfg(test)]
        timeout(IO_TIMEOUT, async {
            let mut line = String::new();
            while !line.ends_with("worker ready\n") {
                line.clear();
                if worker.output.read_line(&mut line).await.unwrap_or(0) == 0 {
                    return Err("rdb_unavailable");
                }
            }
            Ok(())
        })
        .await
        .map_err(|_| "rdb_unavailable")??;
        worker
            .call(Op::Open {
                file,
                version,
                ddl,
                read_only,
            })
            .await
            .map_err(|_| "rdb_unavailable")??;
        Ok(worker)
    }

    pub(super) async fn call(&mut self, op: Op) -> io::Result<Reply> {
        timeout(IO_TIMEOUT, async {
            let mut request = serde_json::to_vec(&op)?;
            request.push(b'\n');
            self.input.write_all(&request).await?;
            let mut line = Vec::new();
            (&mut self.output)
                .take(2 * 1024 * 1024)
                .read_until(b'\n', &mut line)
                .await?;
            Ok(serde_json::from_slice(&line)?)
        })
        .await?
    }

    pub(super) async fn close(mut self) {
        drop(self.input);
        if timeout(Duration::from_secs(2), self.child.wait())
            .await
            .is_err()
        {
            let _ = self.child.kill().await;
        }
    }
}

#[cfg(target_os = "linux")]
fn restrict() -> io::Result<()> {
    unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
            || libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) != 0
        {
            return Err(io::Error::last_os_error());
        }
        if libc::geteuid() == 0 {
            use std::os::unix::fs::MetadataExt;
            let dir = std::fs::metadata(".")?;
            if libc::chroot(c".".as_ptr()) != 0
                || libc::chdir(c"/".as_ptr()) != 0
                || libc::setgroups(0, std::ptr::null()) != 0
                || libc::prctl(libc::PR_SET_SECUREBITS, 3, 0, 0, 0) != 0
                || libc::setresgid(dir.gid(), dir.gid(), dir.gid()) != 0
                || libc::setresuid(dir.uid(), dir.uid(), dir.uid()) != 0
                || libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) != 0
            {
                return Err(io::Error::last_os_error());
            }
            let header = [0x20080522_u32, 0];
            let empty = [0_u32; 6];
            if libc::syscall(libc::SYS_capset, header.as_ptr(), empty.as_ptr()) != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        for (resource, limit) in [
            (libc::RLIMIT_AS, 512 * 1024 * 1024),
            (libc::RLIMIT_NOFILE, 64),
            (libc::RLIMIT_CORE, 0),
        ] {
            let limits = libc::rlimit {
                rlim_cur: limit,
                rlim_max: limit,
            };
            if libc::setrlimit(resource, &limits) != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        libc::umask(0o077);
    }
    Ok(())
}

pub(crate) fn run() -> io::Result<()> {
    #[cfg(target_os = "linux")]
    restrict()?;
    let mut db = None;
    let mut output = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let op: Op = serde_json::from_str(&line?)?;
        let result = match (&db, op) {
            (
                None,
                Op::Open {
                    file,
                    version,
                    ddl,
                    read_only,
                },
            ) if file.file_name() == Some(file.as_os_str()) => {
                let opened = if read_only {
                    Database::open_source(&file, version)
                } else {
                    Database::open(&file, version, ddl.as_deref())
                };
                opened.map(|connection| {
                    db = Some(connection);
                    json!(true)
                })
            }
            (Some(db), Op::Begin) => db.begin().map(|_| json!(true)),
            (Some(db), Op::Commit) => db.commit().map(|_| json!(true)),
            (Some(db), Op::Rollback) => db.rollback().map(|_| json!(true)),
            (Some(db), Op::Statement { query, sql, params }) => db.statement(query, &sql, &params),
            _ => Err("invalid_request"),
        };
        serde_json::to_writer(&mut output, &result)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
    Ok(())
}

#[test]
fn child_process() {
    if std::env::var_os("RDB_TEST_CHILD").is_some() {
        println!("worker ready");
        run().unwrap();
    }
}
