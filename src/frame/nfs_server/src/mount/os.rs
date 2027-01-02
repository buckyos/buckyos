//! What the operating system does for a mount: the SMB client of the platform
//! (Linux kernel CIFS, macOS `mount_smbfs`, Windows UNC paths),
//! directory links, and the platform's own share listing tools.

use super::target::SmbTarget;
use std::path::{Path, PathBuf};

#[cfg(any(windows, test))]
mod windows;
#[cfg(windows)]
pub use windows::{list_shares, smb_mount, smb_read_error};

#[derive(Clone, Default)]
pub struct Credentials {
    pub username: Option<String>,
    pub password: Option<String>,
}

impl Credentials {
    pub fn user(&self) -> Option<&str> {
        self.username.as_deref().filter(|u| !u.is_empty())
    }

    /// `DOMAIN\user` or `DOMAIN/user` split into its two parts.
    pub fn domain_user(&self) -> (Option<&str>, Option<&str>) {
        match self.user() {
            Some(user) => match user.split_once(['\\', '/']) {
                Some((domain, name)) if !domain.is_empty() && !name.is_empty() => (Some(domain), Some(name)),
                _ => (None, Some(user)),
            },
            None => (None, None),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailKind {
    /// The server refused the account or the password.
    Auth,
    /// The server answered, the share (or the folder in it) is not there.
    NoShare,
    /// No answer from the server.
    Unreachable,
    /// This node cannot do it at all (no SMB client, no privilege, no listing tool).
    Unavailable,
    Other,
}

#[derive(Debug, Clone)]
pub struct Failure {
    pub kind: FailKind,
    pub message: String,
}

impl Failure {
    pub fn new(kind: FailKind, message: impl Into<String>) -> Self {
        Failure { kind, message: message.into() }
    }
}

pub type OsResult<T> = Result<T, Failure>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Share {
    pub name: String,
    pub comment: Option<String>,
}

/// Whether a link's target is a real mount point (its device differs from its parent's).
#[cfg(unix)]
pub fn is_mount_point(dir: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (Ok(own), Some(parent)) = (std::fs::metadata(dir), dir.parent()) else { return false };
    std::fs::metadata(parent).is_ok_and(|p| p.dev() != own.dev())
}

#[cfg(not(unix))]
pub fn is_mount_point(_dir: &Path) -> bool {
    false
}

pub fn link_dir(target: &Path, link: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(windows)]
    {
        match std::os::windows::fs::symlink_dir(target, link) {
            Ok(()) => Ok(()),
            // Without the symbolic link privilege a local folder still links as a junction.
            Err(e) if !target.to_string_lossy().starts_with(r"\\") => {
                let done = std::process::Command::new("cmd")
                    .args(["/C", "mklink", "/J"])
                    .arg(link)
                    .arg(target)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success());
                if done { Ok(()) } else { Err(e) }
            }
            Err(e) => Err(e),
        }
    }
}

pub fn unlink_dir(link: &Path) -> std::io::Result<()> {
    if cfg!(windows) {
        std::fs::remove_dir(link).or_else(|_| std::fs::remove_file(link))
    } else {
        std::fs::remove_file(link)
    }
}

#[cfg(not(windows))]
fn find_program(names: &[&str]) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.extend(["/usr/bin", "/bin", "/usr/sbin", "/sbin", "/usr/local/bin", "/opt/homebrew/bin"].map(PathBuf::from));
    names.iter().find_map(|name| dirs.iter().map(|d| d.join(name)).find(|p| p.is_file()))
}

// ---------- SMB mounting ----------

/// Why this node cannot mount SMB shares, or None when it can.
pub fn smb_unavailable() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        if unsafe { libc::geteuid() } != 0 {
            return Some("mounting a network share needs the file service to run as root".to_string());
        }
        None
    }
    #[cfg(target_os = "macos")]
    {
        (!Path::new("/sbin/mount_smbfs").is_file()).then(|| "mount_smbfs is missing on this Mac".to_string())
    }
    #[cfg(windows)]
    {
        None
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        Some("network shares cannot be mounted on this platform".to_string())
    }
}

/// Whether the mount is a directory of its own (`dir`), or the link leads straight to the share.
pub const USES_MOUNT_DIR: bool = cfg!(unix);

/// Where a link to this share points once it is connected.
pub fn link_target(target: &SmbTarget, dir: &Path) -> PathBuf {
    if USES_MOUNT_DIR {
        dir.to_path_buf()
    } else {
        PathBuf::from(target.unc().replace('/', "\\"))
    }
}

/// Kernel option text: a comma inside a value is written twice.
pub fn cifs_option_value(value: &str) -> String {
    value.replace(',', ",,")
}

/// The option string of a kernel CIFS mount. `anonymous` asks for a null session instead of the guest account.
pub fn cifs_options(target: &SmbTarget, ip: &str, creds: &Credentials, owner: (u32, u32), anonymous: bool) -> String {
    let mut options = vec![format!("ip={}", ip), format!("uid={}", owner.0), format!("gid={}", owner.1), "soft".to_string()];
    if let Some(port) = target.port {
        options.push(format!("port={}", port));
    }
    match creds.domain_user() {
        (domain, Some(user)) => {
            if let Some(domain) = domain {
                options.push(format!("domain={}", cifs_option_value(domain)));
            }
            options.push(format!("username={}", cifs_option_value(user)));
            options.push(format!("password={}", cifs_option_value(creds.password.as_deref().unwrap_or(""))));
        }
        _ if anonymous => options.push("sec=none".to_string()),
        _ => {
            options.push("username=guest".to_string());
            options.push("password=".to_string());
        }
    }
    options.join(",")
}

#[cfg(target_os = "linux")]
fn resolve(target: &SmbTarget) -> OsResult<String> {
    use std::net::ToSocketAddrs;
    if let Ok(ip) = target.host.parse::<std::net::IpAddr>() {
        return Ok(ip.to_string());
    }
    let addrs: Vec<std::net::SocketAddr> = (target.host.as_str(), target.port.unwrap_or(445))
        .to_socket_addrs()
        .map_err(|e| Failure::new(FailKind::Unreachable, format!("'{}' cannot be found on the network: {}", target.host, e)))?
        .collect();
    addrs
        .iter()
        .find(|a| a.is_ipv4())
        .or(addrs.first())
        .map(|a| a.ip().to_string())
        .ok_or_else(|| Failure::new(FailKind::Unreachable, format!("'{}' cannot be found on the network", target.host)))
}

#[cfg(target_os = "linux")]
fn cifs_errno(errno: i32, target: &SmbTarget) -> Failure {
    let (kind, message) = match errno {
        libc::EACCES | libc::EKEYREJECTED | libc::EKEYEXPIRED => (FailKind::Auth, "the server refused this account or password".to_string()),
        libc::EPERM => (FailKind::Unavailable, "the file service may not mount file systems here".to_string()),
        libc::ENOENT | libc::ENXIO => (FailKind::NoShare, format!("'{}' has no share or folder at this address", target.host)),
        libc::ENODEV => (FailKind::Unavailable, "this system has no SMB client (the kernel cifs module is missing)".to_string()),
        libc::EHOSTUNREACH | libc::ENETUNREACH | libc::ECONNREFUSED | libc::ETIMEDOUT | libc::EHOSTDOWN | libc::ECONNRESET | libc::EAGAIN => {
            (FailKind::Unreachable, format!("'{}' does not answer as a file server", target.host))
        }
        libc::EOPNOTSUPP | libc::EPROTONOSUPPORT => (FailKind::Unavailable, format!("'{}' only speaks an SMB version this system does not use", target.host)),
        other => (FailKind::Other, format!("mounting failed: {}", std::io::Error::from_raw_os_error(other))),
    };
    Failure::new(kind, message)
}

#[cfg(target_os = "linux")]
pub fn smb_mount(target: &SmbTarget, creds: &Credentials, dir: &Path, owner: (u32, u32)) -> OsResult<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let ip = resolve(target)?;
    let c = |s: &[u8]| CString::new(s).map_err(|_| Failure::new(FailKind::Other, "the address contains a NUL byte"));
    let source = c(target.unc().as_bytes())?;
    let at = c(dir.as_os_str().as_bytes())?;
    let fstype = c(b"cifs")?;
    let attempt = |anonymous: bool| -> Result<(), i32> {
        let data = CString::new(cifs_options(target, &ip, creds, owner, anonymous)).map_err(|_| libc::EINVAL)?;
        let rc = unsafe { libc::mount(source.as_ptr(), at.as_ptr(), fstype.as_ptr(), libc::MS_NOSUID | libc::MS_NODEV, data.as_ptr() as *const libc::c_void) };
        if rc == 0 { Ok(()) } else { Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(libc::EIO)) }
    };
    match attempt(false) {
        Ok(()) => Ok(()),
        // Without an account, a server with no guest account may still take a null session.
        Err(libc::EACCES) if creds.user().is_none() => attempt(true).map_err(|_| cifs_errno(libc::EACCES, target)),
        Err(errno) => Err(cifs_errno(errno, target)),
    }
}

#[cfg(target_os = "linux")]
pub fn smb_unmount(dir: &Path) -> OsResult<()> {
    use std::os::unix::ffi::OsStrExt;
    let at = std::ffi::CString::new(dir.as_os_str().as_bytes()).map_err(|_| Failure::new(FailKind::Other, "bad mount directory"))?;
    if unsafe { libc::umount2(at.as_ptr(), libc::MNT_DETACH) } != 0 {
        let e = std::io::Error::last_os_error();
        if !matches!(e.raw_os_error(), Some(libc::EINVAL) | Some(libc::ENOENT)) {
            return Err(Failure::new(FailKind::Other, format!("unmounting failed: {}", e)));
        }
    }
    Ok(())
}

/// `//[domain;]user[:password]@host[:port]/share[/dir]` as `mount_smbfs` and `smbutil` read it.
pub fn smbfs_url(target: &SmbTarget, creds: &Credentials) -> String {
    use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
    let enc = |s: &str| utf8_percent_encode(s, NON_ALPHANUMERIC).to_string();
    let account = match creds.domain_user() {
        (domain, Some(user)) => format!(
            "{}{}:{}",
            domain.map(|d| format!("{};", enc(d))).unwrap_or_default(),
            enc(user),
            enc(creds.password.as_deref().unwrap_or(""))
        ),
        _ => "guest:".to_string(),
    };
    let port = target.port.map(|p| format!(":{}", p)).unwrap_or_default();
    let mut out = format!("//{}@{}{}", account, target.host, port);
    for seg in std::iter::once(&target.share).chain(&target.dirs).filter(|s| !s.is_empty()) {
        out.push('/');
        out.push_str(&enc(seg));
    }
    out
}

/// Reads what an SMB command line tool printed when it failed.
pub fn classify_tool_error(text: &str, target: &SmbTarget) -> Failure {
    let lower = text.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|n| lower.contains(n));
    let kind = if has(&["logon_failure", "access_denied", "authentication error", "permission denied", "account_disabled", "password_expired", "wrong_password"]) {
        FailKind::Auth
    } else if has(&["bad_network_name", "no such file or directory", "object_name_not_found", "object_path_not_found"]) {
        FailKind::NoShare
    } else if has(&["host_unreachable", "io_timeout", "connection_refused", "timed out", "host is down", "no route to host", "connection refused", "unsuccessful", "network_unreachable", "name_not_found", "could not connect"]) {
        FailKind::Unreachable
    } else {
        FailKind::Other
    };
    client_failure(kind, target)
}

fn client_failure(kind: FailKind, target: &SmbTarget) -> Failure {
    let message = match kind {
        FailKind::Auth => "the server refused this account or password".to_string(),
        FailKind::NoShare => format!("'{}' has no share or folder at this address", target.host),
        FailKind::Unreachable => format!("'{}' does not answer as a file server", target.host),
        _ => format!("the SMB client failed for '{}'", target.host),
    };
    Failure::new(kind, message)
}

/// A share that mounted but cannot be listed.
#[cfg(not(windows))]
pub fn smb_read_error(target: &SmbTarget, e: &std::io::Error) -> Failure {
    if e.kind() == std::io::ErrorKind::NotFound {
        return client_failure(FailKind::NoShare, target);
    }
    if e.kind() != std::io::ErrorKind::PermissionDenied {
        return Failure::new(FailKind::Other, format!("the share cannot be read: {}", e));
    }
    if cfg!(target_os = "macos") {
        // macOS keeps network volumes from programs the user has not allowed (Privacy & Security > Files and Folders).
        return Failure::new(FailKind::Unavailable, "macOS does not let BuckyOS read network volumes yet: allow it under Privacy & Security > Files and Folders > Network Volumes");
    }
    Failure::new(FailKind::Auth, "this account may not read the share")
}

#[cfg(target_os = "macos")]
pub fn smb_mount(target: &SmbTarget, creds: &Credentials, dir: &Path, _owner: (u32, u32)) -> OsResult<()> {
    let out = std::process::Command::new("/sbin/mount_smbfs")
        .args(["-N", "-o", "nobrowse"])
        .arg(smbfs_url(target, creds))
        .arg(dir)
        .output()
        .map_err(|e| Failure::new(FailKind::Unavailable, format!("mount_smbfs cannot run: {}", e)))?;
    if out.status.success() {
        return Ok(());
    }
    Err(classify_tool_error(&String::from_utf8_lossy(&out.stderr), target))
}

#[cfg(target_os = "macos")]
pub fn smb_unmount(dir: &Path) -> OsResult<()> {
    if !is_mount_point(dir) {
        return Ok(());
    }
    let out = std::process::Command::new("/sbin/umount")
        .arg("-f")
        .arg(dir)
        .output()
        .map_err(|e| Failure::new(FailKind::Other, format!("umount cannot run: {}", e)))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(Failure::new(FailKind::Other, format!("unmounting failed: {}", out.status)))
    }
}

#[cfg(windows)]
pub fn smb_unmount(_dir: &Path) -> OsResult<()> {
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn smb_mount(_target: &SmbTarget, _creds: &Credentials, _dir: &Path, _owner: (u32, u32)) -> OsResult<()> {
    Err(Failure::new(FailKind::Unavailable, "network shares cannot be mounted on this platform"))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn smb_unmount(_dir: &Path) -> OsResult<()> {
    Ok(())
}

// ---------- share listing ----------

/// `smbclient -g -L` output: `Disk|name|comment` lines.
pub fn parse_smbclient_shares(text: &str) -> Vec<Share> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '|');
            let (kind, name, comment) = (parts.next()?, parts.next()?, parts.next().unwrap_or(""));
            (kind == "Disk" && !name.is_empty() && !name.ends_with('$'))
                .then(|| Share { name: name.to_string(), comment: Some(comment.trim().to_string()).filter(|c| !c.is_empty()) })
        })
        .collect()
}

/// Columns of a table whose cells are separated by two or more spaces.
fn columns(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cell = String::new();
    let mut spaces = 0;
    for ch in line.trim_end().chars() {
        if ch == ' ' || ch == '\t' {
            spaces += if ch == '\t' { 2 } else { 1 };
            continue;
        }
        if spaces >= 2 && !cell.is_empty() {
            out.push(std::mem::take(&mut cell));
        } else if spaces == 1 && !cell.is_empty() {
            cell.push(' ');
        }
        spaces = 0;
        cell.push(ch);
    }
    if !cell.is_empty() {
        out.push(cell);
    }
    out
}

/// `smbutil view` (macOS) prints a table after a line of dashes;
/// the second column is the type, and file shares are the rows typed `Disk`.
pub fn parse_share_table(text: &str) -> Vec<Share> {
    text.lines()
        .skip_while(|l| !l.trim_start().starts_with("---"))
        .skip(1)
        .map(columns)
        .take_while(|c| !c.is_empty())
        .filter(|c| c.len() >= 2 && c[1].eq_ignore_ascii_case("disk") && !c[0].ends_with('$'))
        .map(|c| Share { name: c[0].clone(), comment: c.get(2).cloned() })
        .collect()
}

/// Which system tool lists the shares of a server here (None: the user types the share name).
pub fn share_lister() -> Option<&'static str> {
    #[cfg(windows)]
    return Some("NetShareEnum");
    #[cfg(not(windows))]
    if cfg!(target_os = "macos") && Path::new("/usr/bin/smbutil").is_file() {
        Some("smbutil")
    } else if find_program(&["smbclient"]).is_some() {
        Some("smbclient")
    } else {
        None
    }
}

#[cfg(not(windows))]
pub fn list_shares(target: &SmbTarget, creds: &Credentials) -> OsResult<Vec<Share>> {
    let unavailable = || Failure::new(FailKind::Unavailable, "this system has no tool that lists the shares of a server; type the share name");
    let run = |command: &mut std::process::Command| command.stdin(std::process::Stdio::null()).output().map_err(|e| Failure::new(FailKind::Unavailable, format!("the share listing tool cannot run: {}", e)));
    match share_lister().ok_or_else(unavailable)? {
        "smbclient" => {
            let program = find_program(&["smbclient"]).ok_or_else(unavailable)?;
            let mut command = std::process::Command::new(program);
            command.args(["-g", "-t", "8", "-L"]).arg(format!("//{}", target.host));
            if let Some(port) = target.port {
                command.args(["-p", &port.to_string()]);
            }
            match creds.domain_user() {
                (domain, Some(user)) => {
                    if let Some(domain) = domain {
                        command.args(["-W", domain]);
                    }
                    command.args(["-U", user]).env("PASSWD", creds.password.as_deref().unwrap_or(""));
                }
                _ => {
                    command.arg("-N");
                }
            }
            let out = run(&mut command)?;
            let text = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            let shares = parse_smbclient_shares(&text);
            if !out.status.success() && shares.is_empty() {
                return Err(classify_tool_error(&text, target));
            }
            Ok(shares)
        }
        "smbutil" => {
            let mut command = std::process::Command::new("/usr/bin/smbutil");
            command.args(["view", "-N"]).arg(smbfs_url(&SmbTarget { share: String::new(), dirs: Vec::new(), ..target.clone() }, creds));
            let out = run(&mut command)?;
            if !out.status.success() {
                return Err(classify_tool_error(&format!("{}\n{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout)), target));
            }
            Ok(parse_share_table(&String::from_utf8_lossy(&out.stdout)))
        }
        _ => Err(unavailable()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nas() -> SmbTarget {
        SmbTarget { host: "nas".into(), port: None, share: "photo".into(), dirs: vec!["2024".into()] }
    }

    #[test]
    fn kernel_options_escape_commas_and_pick_the_account() {
        let creds = Credentials { username: Some(r"HOME\lzc".into()), password: Some("a,b".into()) };
        assert_eq!(
            cifs_options(&nas(), "192.168.1.5", &creds, (1000, 1000), false),
            "ip=192.168.1.5,uid=1000,gid=1000,soft,domain=HOME,username=lzc,password=a,,b"
        );
        let guest = Credentials::default();
        assert!(cifs_options(&nas(), "1.2.3.4", &guest, (0, 0), false).ends_with("username=guest,password="));
        assert!(cifs_options(&SmbTarget { port: Some(1445), ..nas() }, "1.2.3.4", &guest, (0, 0), true).ends_with("port=1445,sec=none"));
    }

    #[test]
    fn tool_addresses_carry_encoded_credentials() {
        let creds = Credentials { username: Some("l zc".into()), password: Some("p@ss/1".into()) };
        assert_eq!(smbfs_url(&nas(), &creds), "//l%20zc:p%40ss%2F1@nas/photo/2024");
        assert_eq!(smbfs_url(&SmbTarget { port: Some(1445), ..nas() }, &Credentials::default()), "//guest:@nas:1445/photo/2024");
    }

    #[test]
    fn share_listings_keep_file_shares_only() {
        let smbclient = "Disk|photo|Family photos\nDisk|print$|Printer Drivers\nIPC|IPC$|IPC Service\nDisk|My Share|\nsession setup ok\n";
        assert_eq!(
            parse_smbclient_shares(smbclient),
            vec![Share { name: "photo".into(), comment: Some("Family photos".into()) }, Share { name: "My Share".into(), comment: None }]
        );
        let smbutil = "Share                                           Type    Comments\n-------------------------------\nphoto                                           Disk    \nMy Share                                        Disk    Stuff here\nIPC$                                            Pipe    IPC Service\n\n3 shares listed\n";
        let names: Vec<String> = parse_share_table(smbutil).into_iter().map(|s| s.name).collect();
        assert_eq!(names, vec!["photo", "My Share"]);
        let localized = "共享名  类型  备注\n------------------\n照片  Disk  家庭相册\n";
        assert_eq!(parse_share_table(localized), vec![Share { name: "照片".into(), comment: Some("家庭相册".into()) }]);
    }

    #[test]
    fn tool_errors_are_told_apart() {
        let kind = |text: &str| classify_tool_error(text, &nas()).kind;
        assert_eq!(kind("session setup failed: NT_STATUS_LOGON_FAILURE"), FailKind::Auth);
        assert_eq!(kind("会话建立失败：NT_STATUS_LOGON_FAILURE"), FailKind::Auth);
        assert_eq!(kind("连接共享“照片”失败：NT_STATUS_BAD_NETWORK_NAME"), FailKind::NoShare);
        assert_eq!(kind("mount_smbfs: server rejected the connection: Authentication error"), FailKind::Auth);
        assert_eq!(kind("tree connect failed: NT_STATUS_BAD_NETWORK_NAME"), FailKind::NoShare);
        assert_eq!(kind("do_connect: Connection to nas failed (Error NT_STATUS_HOST_UNREACHABLE)"), FailKind::Unreachable);
        assert_eq!(kind("something else"), FailKind::Other);
    }

    #[test]
    fn tool_errors_never_echo_credentials() {
        let creds = Credentials { username: Some("nasuser".into()), password: Some("p@ss/1".into()) };
        let url = smbfs_url(&nas(), &creds);
        for text in [
            format!("mount_smbfs: mount error: {url}: File exists"),
            format!("smbutil: {url}: 服务器拒绝访问"),
            format!("mount_smbfs: {url}: Authentication error"),
            "smbclient: //nasuser:p@ss/1@nas/photo: failure".into(),
        ] {
            let error = classify_tool_error(&text, &nas());
            assert!(!error.message.contains("nasuser"));
            assert!(!error.message.contains("p%40ss%2F1"));
            assert!(!error.message.contains("p@ss/1"));
        }
    }
}
