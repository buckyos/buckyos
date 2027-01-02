use super::{client_failure, FailKind, Failure, OsResult, Share, SmbTarget};
#[cfg(windows)]
use super::{Credentials, Path};

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct NetResourceW {
    scope: u32,
    resource_type: u32,
    display_type: u32,
    usage: u32,
    local_name: *const u16,
    remote_name: *const u16,
    comment: *const u16,
    provider: *const u16,
}

#[repr(C)]
struct ShareInfo1 {
    netname: *const u16,
    share_type: u32,
    remark: *const u16,
}

#[cfg(windows)]
#[link(name = "mpr")]
extern "system" {
    fn WNetAddConnection2W(resource: *const NetResourceW, password: *const u16, username: *const u16, flags: u32) -> u32;
}

#[cfg(windows)]
#[link(name = "netapi32")]
extern "system" {
    fn NetShareEnum(server: *const u16, level: u32, buffer: *mut *mut ShareInfo1, max_len: u32, read: *mut u32, total: *mut u32, resume: *mut u32) -> u32;
    fn NetApiBufferFree(buffer: *mut std::ffi::c_void) -> u32;
}

fn smb_error(code: u32, target: &SmbTarget) -> Failure {
    let kind = match code {
        5 | 65 | 86 | 1219 | 1244 | 1272 | 1317 | 1323 | 1326..=1331 | 1385 | 1793 | 1907 | 1909 | 2202 | 2203 => FailKind::Auth,
        2 | 3 | 67 | 2310 => FailKind::NoShare,
        51 | 53 | 58 | 64 | 121 | 1203 | 1222 | 1225 | 1231..=1234 | 1236 | 1256 | 1460 | 1722 | 2351 => FailKind::Unreachable,
        _ => return Failure::new(FailKind::Other, format!("the SMB client failed (Windows error {code})")),
    };
    client_failure(kind, target)
}

pub fn smb_read_error(target: &SmbTarget, error: &std::io::Error) -> Failure {
    match error.raw_os_error() {
        Some(code) => smb_error(code as u32, target),
        None => client_failure(FailKind::Other, target),
    }
}

fn wide(value: &str) -> OsResult<Vec<u16>> {
    if value.contains('\0') {
        return Err(Failure::new(FailKind::Other, "an SMB parameter contains a NUL byte"));
    }
    Ok(value.encode_utf16().chain([0]).collect())
}

#[cfg(windows)]
fn connect(target: &SmbTarget, creds: &Credentials) -> OsResult<()> {
    const CONNECT_TEMPORARY: u32 = 4;
    let share = if target.share.is_empty() { "IPC$" } else { &target.share };
    let remote = wide(&format!(r"\\{}\{}", target.host, share))?;
    let user = wide(&creds.user().unwrap_or("guest").replace('/', "\\"))?;
    let password = wide(creds.password.as_deref().unwrap_or(""))?;
    let resource = NetResourceW { remote_name: remote.as_ptr(), ..Default::default() };
    let status = unsafe { WNetAddConnection2W(&resource, password.as_ptr(), user.as_ptr(), CONNECT_TEMPORARY) };
    if status != 0 {
        return Err(smb_error(status, target));
    }
    Ok(())
}

#[cfg(windows)]
pub fn smb_mount(target: &SmbTarget, creds: &Credentials, dir: &Path, _owner: (u32, u32)) -> OsResult<()> {
    let path = super::link_target(target, dir);
    let probe = || std::fs::read_dir(&path).map(|_| ()).map_err(|e| smb_read_error(target, &e));
    if creds.user().is_none() {
        match probe() {
            Err(e) if matches!(e.kind, FailKind::Auth | FailKind::Other) => {}
            result => return result,
        }
    }
    connect(target, creds)?;
    probe()
}

unsafe fn read_wide(ptr: *const u16) -> Option<String> {
    if ptr.is_null() || *ptr == 0 {
        return None;
    }
    let mut len = 0;
    while *ptr.add(len) != 0 {
        len += 1;
    }
    Some(String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len)))
}

unsafe fn disk_share(row: &ShareInfo1) -> Option<Share> {
    const STYPE_MASK: u32 = 0xff;
    const STYPE_DISKTREE: u32 = 0;
    if row.share_type & STYPE_MASK != STYPE_DISKTREE {
        return None;
    }
    let name = read_wide(row.netname).filter(|s| !s.ends_with('$'))?;
    Some(Share { name, comment: read_wide(row.remark) })
}

#[cfg(windows)]
pub fn list_shares(target: &SmbTarget, creds: &Credentials) -> OsResult<Vec<Share>> {
    const ERROR_MORE_DATA: u32 = 234;
    if creds.user().is_some() {
        connect(target, creds)?;
    }
    let server = wide(&format!(r"\\{}", target.host))?;
    let mut shares = Vec::new();
    let mut resume = 0;
    loop {
        let mut buffer = std::ptr::null_mut();
        let (mut read, mut total) = (0, 0);
        let status = unsafe { NetShareEnum(server.as_ptr(), 1, &mut buffer, u32::MAX, &mut read, &mut total, &mut resume) };
        if !buffer.is_null() {
            unsafe {
                if matches!(status, 0 | ERROR_MORE_DATA) {
                    let rows = std::slice::from_raw_parts(buffer, read as usize);
                    shares.extend(rows.iter().filter_map(|row| disk_share(row)));
                }
                NetApiBufferFree(buffer.cast());
            }
        }
        match status {
            0 => return Ok(shares),
            ERROR_MORE_DATA if read > 0 => continue,
            _ => return Err(smb_error(status, target)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mount::target::Target;

    #[test]
    fn smb_errors_use_the_status_independently_of_locale() {
        let target = SmbTarget { host: "10.5.53.67".into(), port: None, share: "照片".into(), dirs: vec![] };
        for code in [5, 65, 86, 1219, 1272, 1326, 1331, 1909] {
            assert_eq!(smb_error(code, &target).kind, FailKind::Auth);
        }
        for code in [2, 3, 67, 2310] {
            assert_eq!(smb_error(code, &target).kind, FailKind::NoShare);
        }
        for code in [53, 1231, 1232, 1233, 1234, 1256, 1722] {
            assert_eq!(smb_error(code, &target).kind, FailKind::Unreachable);
        }
        assert_eq!(smb_error(9999, &target).kind, FailKind::Other);
        assert_eq!(smb_read_error(&target, &std::io::Error::from_raw_os_error(5)).kind, FailKind::Auth);
    }

    #[test]
    fn share_info_preserves_unicode_names_and_remarks() {
        let name = wide("照片  旅行").unwrap();
        let remark = wide("家庭相册 📷").unwrap();
        let mut row = ShareInfo1 { netname: name.as_ptr(), share_type: 0, remark: remark.as_ptr() };
        let share = unsafe { disk_share(&row) }.unwrap();
        assert_eq!(share.name, "照片  旅行");
        assert_eq!(share.comment.as_deref(), Some("家庭相册 📷"));
        let server = SmbTarget { host: "nas".into(), port: None, share: String::new(), dirs: vec![] };
        let target = server.child(&share.name);
        assert_eq!(Target::parse(&target.url()).unwrap().0, Target::Smb(target));

        row.remark = std::ptr::null();
        row.share_type = 0x4000_0000;
        assert_eq!(unsafe { disk_share(&row) }.unwrap().comment, None);
        row.share_type = 1;
        assert!(unsafe { disk_share(&row) }.is_none());
        let hidden = wide("隐藏$").unwrap();
        row.netname = hidden.as_ptr();
        row.share_type = 0;
        assert!(unsafe { disk_share(&row) }.is_none());
        assert!(wide("user\0name").is_err());
    }
}
