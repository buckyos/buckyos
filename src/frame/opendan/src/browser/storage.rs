//! `browser.storage`: the room the browser takes on the disk — its profile
//! with the cache, and its downloads — measured when asked, at most once a
//! minute. The browser is not started for it.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{now_ms, BrowserModule};

/// How long a measurement is answered with.
pub const FRESH: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct Storage {
    measured: tokio::sync::Mutex<Option<(Instant, Value)>>,
}

/// Bytes of the files under `dir`; links are not followed.
pub fn bytes_under(dir: &Path) -> u64 {
    let mut total = 0;
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                dirs.push(entry.path());
            } else if meta.is_file() {
                total += meta.len();
            }
        }
    }
    total
}

impl BrowserModule {
    /// `browser.storage`.
    pub async fn storage(&self) -> Value {
        let mut measured = self.storage.measured.lock().await;
        if let Some((at, value)) = measured.as_ref().filter(|(at, _)| at.elapsed() < FRESH) {
            log::debug!("browser: storage measured {}s ago", at.elapsed().as_secs());
            return value.clone();
        }
        let (profile, cache, downloads): (PathBuf, PathBuf, PathBuf) = (self.dirs.profile.clone(), self.dirs.cache.clone(), self.dirs.downloads.clone());
        let (profile, downloads) = tokio::task::spawn_blocking(move || (bytes_under(&profile) + bytes_under(&cache), bytes_under(&downloads)))
            .await
            .unwrap_or_default();
        let value = json!({ "profile_bytes": profile, "downloads_bytes": downloads, "measured_at_ms": now_ms() });
        *measured = Some((Instant::now(), value.clone()));
        value
    }

    /// What was measured is not answered with any more.
    pub(super) async fn storage_changed(&self) {
        *self.storage.measured.lock().await = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_counted_and_links_are_not_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        std::fs::create_dir_all(dir.join("Default").join("Cache")).unwrap();
        std::fs::write(dir.join("Local State"), vec![0u8; 100]).unwrap();
        std::fs::write(dir.join("Default").join("Cache").join("data_0"), vec![0u8; 4000]).unwrap();
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("big"), vec![0u8; 50_000]).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, dir.join("link")).unwrap();
        assert_eq!(bytes_under(&dir), 4100);
        assert_eq!(bytes_under(&tmp.path().join("missing")), 0);
    }
}
