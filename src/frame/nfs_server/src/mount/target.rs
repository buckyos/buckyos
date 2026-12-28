//! Mount target addresses: `file:///<path>` on this node, `smb://<host>[:port]/<share>[/<dir>...]`.

use crate::error::{invalid, NfsError, NfsResult, ErrorCode};
use crate::fsutil::{file_uri, host_join, normalize_rel};
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, CONTROLS};
use serde_json::json;
use std::path::PathBuf;

const SEGMENT: &AsciiSet = &CONTROLS
    .add(b' ').add(b'"').add(b'#').add(b'%').add(b'<').add(b'>').add(b'?').add(b'/')
    .add(b'[').add(b'\\').add(b']').add(b'^').add(b'`').add(b'{').add(b'|').add(b'}').add(b'@').add(b':');

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmbTarget {
    pub host: String,
    pub port: Option<u16>,
    /// Empty for a server address that names no share yet (browsing only).
    pub share: String,
    pub dirs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A directory of this node: realm path as the host realm writes it (`Users/alice`, `C:/Users`).
    File { rel: String },
    Smb(SmbTarget),
}

/// Credentials typed into an address (`smb://user:password@host/...`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UrlCredentials {
    pub username: Option<String>,
    pub password: Option<String>,
}

fn decode(text: &str) -> NfsResult<String> {
    percent_decode_str(text).decode_utf8().map(|s| s.into_owned()).map_err(|_| invalid("the address is not valid UTF-8"))
}

fn unsupported_scheme(input: &str) -> NfsError {
    NfsError::new(ErrorCode::Unsupported, format!("'{}' cannot be mounted: only file:// and smb:// addresses are supported", input))
        .with("reason", json!("mount_scheme"))
}

impl SmbTarget {
    pub fn url(&self) -> String {
        let host = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        let mut out = format!("smb://{}", host);
        if let Some(port) = self.port {
            out.push_str(&format!(":{}", port));
        }
        for seg in std::iter::once(&self.share).chain(&self.dirs).filter(|s| !s.is_empty()) {
            out.push('/');
            out.push_str(&utf8_percent_encode(seg, SEGMENT).to_string());
        }
        out
    }

    /// `//host/share[/dir...]`, the form the system mounters take.
    pub fn unc(&self) -> String {
        let mut out = format!("//{}/{}", self.host, self.share);
        for dir in &self.dirs {
            out.push('/');
            out.push_str(dir);
        }
        out
    }

    pub fn with_share(&self, share: &str) -> SmbTarget {
        SmbTarget { share: share.to_string(), dirs: Vec::new(), ..self.clone() }
    }

    pub fn child(&self, name: &str) -> SmbTarget {
        let mut next = self.clone();
        if next.share.is_empty() {
            next.share = name.to_string();
        } else {
            next.dirs.push(name.to_string());
        }
        next
    }

    pub fn parent(&self) -> Option<SmbTarget> {
        let mut next = self.clone();
        if next.dirs.pop().is_some() {
            return Some(next);
        }
        if next.share.is_empty() {
            return None;
        }
        next.share.clear();
        Some(next)
    }
}

impl Target {
    /// Accepts the two schemes, a bare absolute path, and the `\\host\share` / `//host/share` spellings.
    pub fn parse(input: &str) -> NfsResult<(Target, UrlCredentials)> {
        let text = input.trim();
        if text.is_empty() {
            return Err(invalid("a mount needs a target address"));
        }
        let lower = text.to_ascii_lowercase();
        if let Some(rest) = text.strip_prefix("\\\\").or_else(|| text.strip_prefix("//")) {
            return parse_smb(&rest.replace('\\', "/"), false);
        }
        if lower.starts_with("smb://") {
            return parse_smb(&text[6..], true);
        }
        if lower.starts_with("file://") {
            let rest = &text[7..];
            let path = if rest.starts_with('/') {
                rest
            } else if let Some(path) = rest.strip_prefix("localhost").filter(|p| p.starts_with('/')) {
                path
            } else {
                return Err(invalid("a file:// address names a folder of this device: file:///<path>"));
            };
            return Ok((Target::File { rel: normalize_rel(&decode(path)?)? }, UrlCredentials::default()));
        }
        let drive = text.as_bytes().get(1) == Some(&b':') && text.as_bytes()[0].is_ascii_alphabetic();
        if text.starts_with('/') || drive {
            return Ok((Target::File { rel: normalize_rel(&text.replace('\\', "/"))? }, UrlCredentials::default()));
        }
        Err(unsupported_scheme(text))
    }

    pub fn url(&self) -> String {
        match self {
            Target::File { rel } => file_uri(rel),
            Target::Smb(smb) => smb.url(),
        }
    }

    pub fn scheme(&self) -> &'static str {
        match self {
            Target::File { .. } => "file",
            Target::Smb(_) => "smb",
        }
    }
}

/// The directory a `file://` realm path names on this node (None: the Windows drive list).
pub fn local_dir(rel: &str) -> Option<PathBuf> {
    let root = if cfg!(windows) { PathBuf::new() } else { PathBuf::from("/") };
    host_join(&root, rel).filter(|p| !p.as_os_str().is_empty())
}

fn parse_smb(rest: &str, encoded: bool) -> NfsResult<(Target, UrlCredentials)> {
    let text = |s: &str| if encoded { decode(s) } else { Ok(s.to_string()) };
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (userinfo, hostport) = match authority.rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, authority),
    };
    let mut credentials = UrlCredentials::default();
    if let Some(userinfo) = userinfo {
        let (user, password) = match userinfo.split_once(':') {
            Some((user, password)) => (user, Some(password)),
            None => (userinfo, None),
        };
        credentials.username = Some(text(user)?).filter(|u| !u.is_empty());
        credentials.password = password.map(text).transpose()?;
    }
    let (host, port) = if let Some(v6) = hostport.strip_prefix('[') {
        let (addr, tail) = v6.split_once(']').ok_or_else(|| invalid("bad IPv6 server address"))?;
        (addr.to_string(), tail.strip_prefix(':'))
    } else {
        match hostport.rsplit_once(':') {
            Some((host, port)) => (host.to_string(), Some(port)),
            None => (hostport.to_string(), None),
        }
    };
    let port = match port {
        Some(p) => Some(p.parse::<u16>().ok().filter(|p| *p != 0).ok_or_else(|| invalid("bad server port"))?),
        None => None,
    };
    let host = host.trim().to_ascii_lowercase();
    if host.is_empty() || host.len() > 253 || !host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':')) {
        return Err(invalid("an smb:// address needs a server name or IP address"));
    }
    let mut segments = Vec::new();
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        let seg = text(seg)?;
        if seg == "." || seg == ".." || seg.chars().any(|c| c == '\\' || c == '/' || c.is_control()) || seg.len() > 255 {
            return Err(invalid(format!("'{}' cannot be part of a share address", seg)));
        }
        segments.push(seg);
    }
    let mut segments = segments.into_iter();
    let share = segments.next().unwrap_or_default();
    Ok((Target::Smb(SmbTarget { host, port: port.filter(|p| *p != 445), share, dirs: segments.collect() }), credentials))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn smb(input: &str) -> (SmbTarget, UrlCredentials) {
        match Target::parse(input).unwrap() {
            (Target::Smb(t), c) => (t, c),
            other => panic!("not smb: {:?}", other),
        }
    }

    #[test]
    fn smb_addresses() {
        let (t, c) = smb("smb://192.168.100.1/photo");
        assert_eq!((t.host.as_str(), t.port, t.share.as_str(), t.dirs.len()), ("192.168.100.1", None, "photo", 0));
        assert_eq!(c, UrlCredentials::default());
        assert_eq!(t.url(), "smb://192.168.100.1/photo");
        assert_eq!(t.unc(), "//192.168.100.1/photo");

        let (t, c) = smb("SMB://lzc:p%40ss%3Aw@NAS.local:1445/My%20Share/2024/trip/");
        assert_eq!(t.host, "nas.local");
        assert_eq!(t.port, Some(1445));
        assert_eq!(t.share, "My Share");
        assert_eq!(t.dirs, vec!["2024", "trip"]);
        assert_eq!(c.username.as_deref(), Some("lzc"));
        assert_eq!(c.password.as_deref(), Some("p@ss:w"));
        assert_eq!(t.url(), "smb://nas.local:1445/My%20Share/2024/trip");
        assert_eq!(t.parent().unwrap().url(), "smb://nas.local:1445/My%20Share/2024");

        let (t, _) = smb(r"\\NAS\photo\2024");
        assert_eq!(t.url(), "smb://nas/photo/2024");
        let (t, _) = smb("smb://nas:445");
        assert_eq!((t.share.as_str(), t.port), ("", None));
        assert_eq!(t.child("photo").url(), "smb://nas/photo");
        assert!(t.parent().is_none());
        let (t, _) = smb("smb://[fe80::1]/a");
        assert_eq!(t.url(), "smb://[fe80::1]/a");
    }

    #[test]
    fn file_addresses() {
        let file = |input: &str| match Target::parse(input).unwrap().0 {
            Target::File { rel } => rel,
            other => panic!("not file: {:?}", other),
        };
        assert_eq!(file("file:///mnt/disk1/My%20Photos"), "mnt/disk1/My Photos");
        assert_eq!(file("/mnt/disk1"), "mnt/disk1");
        assert_eq!(file("file://localhost/srv"), "srv");
        assert_eq!(file(r"C:\Users\alice"), "C:/Users/alice");
        assert_eq!(Target::parse("file:///mnt/a b").unwrap().0.url(), "file:///mnt/a%20b");
        assert_eq!(Target::parse("file:///C:/Users").unwrap().0.url(), "file:///C:/Users");
    }

    #[test]
    fn rejected_addresses() {
        for bad in ["", "ftp://host/a", "smb:///share", "smb://host/a/../b", "file://otherhost/a", "file:///a/../b", "relative/path", "smb://ho st/a", "smb://host:0/a"] {
            assert!(Target::parse(bad).is_err(), "{} should be rejected", bad);
        }
        assert_eq!(Target::parse("cyfs://other.zone/photo").unwrap_err().code, ErrorCode::Unsupported);
    }
}
