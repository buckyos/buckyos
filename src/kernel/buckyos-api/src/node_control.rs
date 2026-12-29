//! `buckyos-node-control`, which the BuckyOS App shares, and what only BuckyOS itself needs.
//! A change the App needs too belongs in buckyos/buckyos-client-libs.

pub use buckyos_node_control::*;

#[cfg(windows)]
use std::path::PathBuf;

#[cfg(windows)]
pub fn aiws_windows_user() -> Option<(String, PathBuf)> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY},
        System::{
            Threading::{GetCurrentProcess, OpenProcessToken},
            WindowsProgramming::GetUserNameW,
        },
        UI::Shell::GetUserProfileDirectoryW,
    };

    let mut token = std::ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return None;
    }
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut elevation = TOKEN_ELEVATION::default();
    let mut size = 0;
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        )
    } == 0
        || elevation.TokenIsElevated != 0
    {
        return None;
    }
    let mut name = [0u16; 257];
    let mut len = name.len() as u32;
    if unsafe { GetUserNameW(name.as_mut_ptr(), &mut len) } == 0 || len <= 1 {
        return None;
    }
    let name = String::from_utf16(&name[..len as usize - 1]).ok()?;
    if matches!(
        name.to_ascii_lowercase().as_str(),
        "root" | "administrator" | "system" | "local service" | "network service"
    ) {
        return None;
    }
    let mut home = vec![0u16; 32768];
    let mut len = home.len() as u32;
    if unsafe { GetUserProfileDirectoryW(token.as_raw_handle(), home.as_mut_ptr(), &mut len) } == 0
        || len <= 1
    {
        return None;
    }
    let end = home.iter().position(|ch| *ch == 0)?;
    let home = PathBuf::from(String::from_utf16(&home[..end]).ok()?);
    (home.is_absolute() && home.parent().is_some()).then_some((name, home))
}
