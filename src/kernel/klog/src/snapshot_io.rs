use serde::{Deserialize, Serialize};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[cfg(test)]
mod faults;

pub const COPY_BUFFER_BYTES: usize = 64 * 1024;
pub const MAX_INLINE_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_META_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SnapshotLimits {
    pub max_snapshot_bytes: u64,
    pub max_temporary_bytes: u64,
}

impl Default for SnapshotLimits {
    fn default() -> Self {
        Self {
            max_snapshot_bytes: 2 * 1024 * 1024 * 1024,
            max_temporary_bytes: 8 * 1024 * 1024 * 1024,
        }
    }
}

impl SnapshotLimits {
    pub fn validate(&self) -> Result<(), String> {
        if self.max_snapshot_bytes < MAX_INLINE_BYTES
            || self.max_snapshot_bytes > 1024 * 1024 * 1024 * 1024
        {
            return Err("snapshot max_snapshot_bytes must be between 16 MiB and 1 TiB".into());
        }
        if self.max_temporary_bytes < self.max_snapshot_bytes
            || self.max_temporary_bytes > 8 * 1024 * 1024 * 1024 * 1024
        {
            return Err(
                "snapshot max_temporary_bytes must cover max_snapshot_bytes and be at most 8 TiB"
                    .into(),
            );
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct SnapshotResources {
    pub limits: SnapshotLimits,
    used: AtomicU64,
    peak: AtomicU64,
    #[cfg(test)]
    fault: Mutex<Option<faults::IoFault>>,
    #[cfg(test)]
    gate: Mutex<Option<faults::IoGate>>,
}

impl SnapshotResources {
    pub fn new(limits: SnapshotLimits) -> Result<Arc<Self>, String> {
        limits.validate()?;
        Ok(Arc::new(Self {
            limits,
            used: AtomicU64::new(0),
            peak: AtomicU64::new(0),
            #[cfg(test)]
            fault: Mutex::new(None),
            #[cfg(test)]
            gate: Mutex::new(None),
        }))
    }

    pub fn used(&self) -> u64 {
        self.used.load(Ordering::SeqCst)
    }
    pub fn peak(&self) -> u64 {
        self.peak.load(Ordering::SeqCst)
    }
    pub fn report(&self) -> SnapshotResourceReport {
        SnapshotResourceReport {
            limits: self.limits,
            reserved_bytes: self.used(),
            peak_reserved_bytes: self.peak(),
        }
    }

    pub fn reserve(self: &Arc<Self>, bytes: u64, directory: &Path) -> io::Result<Reservation> {
        let available = fs2::available_space(directory)?;
        if available < bytes {
            return Err(io::Error::other(format!(
                "Insufficient snapshot space: required={bytes}, available={available}"
            )));
        }
        self.reserve_existing(bytes)
    }

    pub fn reserve_existing(self: &Arc<Self>, bytes: u64) -> io::Result<Reservation> {
        let old = self
            .used
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |used| {
                used.checked_add(bytes)
                    .filter(|next| *next <= self.limits.max_temporary_bytes)
            })
            .map_err(|used| {
                io::Error::other(format!(
                    "Snapshot temporary budget exceeded: used={used}, requested={bytes}, limit={}",
                    self.limits.max_temporary_bytes
                ))
            })?;
        self.peak.fetch_max(old + bytes, Ordering::SeqCst);
        Ok(Reservation {
            resources: self.clone(),
            bytes,
        })
    }
}

#[derive(Debug)]
pub struct Reservation {
    resources: Arc<SnapshotResources>,
    bytes: u64,
}
impl Reservation {
    pub fn shrink(&mut self, bytes: u64) -> io::Result<()> {
        if bytes > self.bytes {
            return Err(io::Error::other("Snapshot exceeded reserved bytes"));
        }
        self.resources
            .used
            .fetch_sub(self.bytes - bytes, Ordering::SeqCst);
        self.bytes = bytes;
        Ok(())
    }
    pub fn bytes(&self) -> u64 {
        self.bytes
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        self.resources.used.fetch_sub(self.bytes, Ordering::SeqCst);
    }
}

#[derive(Debug)]
pub struct SnapshotPath {
    path: Mutex<PathBuf>,
    delete: AtomicBool,
    reservation: Mutex<Option<Reservation>>,
    root_lock: Mutex<Option<Arc<std::fs::File>>>,
}
impl SnapshotPath {
    pub fn new(path: PathBuf, reservation: Reservation, delete: bool) -> Arc<Self> {
        Arc::new(Self {
            path: Mutex::new(path),
            delete: AtomicBool::new(delete),
            reservation: Mutex::new(Some(reservation)),
            root_lock: Mutex::new(None),
        })
    }
    pub fn hold_root_lock(&self, lock: Arc<std::fs::File>) {
        *self.root_lock.lock().unwrap() = Some(lock);
    }
    pub fn path(&self) -> PathBuf {
        self.path.lock().unwrap().clone()
    }
    pub fn set_path(&self, path: PathBuf) {
        *self.path.lock().unwrap() = path;
    }
    pub fn replace_reservation(&self, reservation: Reservation) {
        *self.reservation.lock().unwrap() = Some(reservation);
    }
    pub fn keep(&self) {
        self.delete.store(false, Ordering::SeqCst);
    }
    pub fn retire(&self) {
        self.delete.store(true, Ordering::SeqCst);
    }
    pub fn shrink(&self, bytes: u64) -> io::Result<()> {
        self.reservation
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .shrink(bytes)
    }
}
impl Drop for SnapshotPath {
    fn drop(&mut self) {
        if self.delete.load(Ordering::SeqCst) {
            let path = self.path.get_mut().unwrap();
            let result = match std::fs::symlink_metadata(&*path) {
                Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&*path),
                Ok(_) => std::fs::remove_file(&*path),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            };
            if let Err(error) = result {
                error!(
                    "Snapshot cleanup failed at {}: {error}; retaining reservation until restart",
                    path.display()
                );
                if let Some(reservation) = self.reservation.get_mut().unwrap().take() {
                    std::mem::forget(reservation);
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum SnapshotPayload {
    Inline(Vec<u8>),
    File {
        file: Arc<SnapshotPath>,
        offset: u64,
        length: u64,
    },
}
impl From<Vec<u8>> for SnapshotPayload {
    fn from(data: Vec<u8>) -> Self {
        Self::Inline(data)
    }
}
impl SnapshotPayload {
    pub fn len(&self) -> u64 {
        match self {
            Self::Inline(v) => v.len() as u64,
            Self::File { length, .. } => *length,
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn reader(&self) -> io::Result<Box<dyn Read + Send>> {
        match self {
            Self::Inline(v) => Ok(Box::new(io::Cursor::new(v.clone()))),
            Self::File {
                file,
                offset,
                length,
            } => {
                let mut reader = std::fs::File::open(file.path())?;
                reader.seek(SeekFrom::Start(*offset))?;
                Ok(Box::new(PayloadReader {
                    reader: reader.take(*length),
                    _guard: file.clone(),
                }))
            }
        }
    }
    pub fn read_small(&self) -> io::Result<Vec<u8>> {
        if self.len() > MAX_INLINE_BYTES {
            return Err(io::Error::other(
                "Inline snapshot exceeds 16 MiB; use file snapshots",
            ));
        }
        let mut data = Vec::with_capacity(self.len() as usize);
        self.reader()?.read_to_end(&mut data)?;
        if data.len() as u64 != self.len() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(data)
    }
}

struct PayloadReader {
    reader: std::io::Take<std::fs::File>,
    _guard: Arc<SnapshotPath>,
}
impl Read for PayloadReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.reader.read(buffer)
    }
}

pub fn copy_exact(reader: &mut dyn Read, writer: &mut dyn Write, length: u64) -> io::Result<()> {
    let mut buffer = [0; COPY_BUFFER_BYTES];
    let mut remaining = length;
    while remaining != 0 {
        let count = remaining.min(buffer.len() as u64) as usize;
        reader.read_exact(&mut buffer[..count])?;
        writer.write_all(&buffer[..count])?;
        remaining -= count as u64;
    }
    Ok(())
}

pub fn directory_bytes(path: &Path) -> io::Result<u64> {
    let mut size = 0u64;
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        let meta = entry.metadata()?;
        if entry.file_type()?.is_symlink() {
            return Err(io::Error::other("Snapshot directory contains a symlink"));
        }
        let length = if meta.is_dir() {
            directory_bytes(&entry.path())?
        } else {
            meta.len()
        };
        size = size
            .checked_add(length)
            .ok_or_else(|| io::Error::other("Snapshot size overflow"))?;
    }
    Ok(size)
}

#[derive(Debug)]
pub struct SnapshotFile {
    file: Option<tokio::fs::File>,
    guard: Option<Arc<SnapshotPath>>,
    limit: u64,
    position: u64,
}
impl SnapshotFile {
    pub fn new(file: tokio::fs::File, guard: Arc<SnapshotPath>, limit: u64) -> Self {
        Self {
            file: Some(file),
            guard: Some(guard),
            limit,
            position: 0,
        }
    }
    pub fn untracked(file: tokio::fs::File) -> Self {
        Self {
            file: Some(file),
            guard: None,
            limit: 0,
            position: 0,
        }
    }
    pub async fn try_clone(&self) -> io::Result<Self> {
        Ok(Self {
            file: Some(self.file.as_ref().unwrap().try_clone().await?),
            guard: self.guard.clone(),
            limit: 0,
            position: self.position,
        })
    }
    pub async fn sync_all(&self) -> io::Result<()> {
        #[cfg(test)]
        if let Some(guard) = &self.guard {
            guard
                .test_resources()
                .sync_io("receive-sync", self.metadata().await?.len())?;
        }
        self.file.as_ref().unwrap().sync_all().await
    }
    pub async fn metadata(&self) -> io::Result<std::fs::Metadata> {
        self.file.as_ref().unwrap().metadata().await
    }
    pub fn guard(&self) -> Option<Arc<SnapshotPath>> {
        self.guard.clone()
    }
}
impl tokio::io::AsyncRead for SnapshotFile {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        let before = buf.filled().len();
        let result = std::pin::Pin::new(self.file.as_mut().unwrap()).poll_read(cx, buf);
        self.position += (buf.filled().len() - before) as u64;
        result
    }
}
impl tokio::io::AsyncWrite for SnapshotFile {
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<io::Result<usize>> {
        if self
            .position
            .checked_add(buf.len() as u64)
            .is_none_or(|end| end > self.limit)
        {
            return std::task::Poll::Ready(Err(io::Error::other(
                "Snapshot receive byte limit exceeded",
            )));
        }
        #[cfg(test)]
        let resources = self.guard.as_ref().map(|g| g.test_resources());
        #[cfg(test)]
        let buf = match &resources {
            Some(resources) => &buf[..resources.permit_io("receive-write", buf.len())?],
            None => buf,
        };
        let result = std::pin::Pin::new(self.file.as_mut().unwrap()).poll_write(cx, buf);
        if let std::task::Poll::Ready(Ok(count)) = &result {
            self.position += *count as u64;
            #[cfg(test)]
            if let Some(resources) = &resources {
                resources.completed_io("receive-write", *count);
            }
        }
        result
    }
    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        std::pin::Pin::new(self.file.as_mut().unwrap()).poll_flush(cx)
    }
    fn poll_shutdown(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        std::pin::Pin::new(self.file.as_mut().unwrap()).poll_shutdown(cx)
    }
}
impl tokio::io::AsyncSeek for SnapshotFile {
    fn start_seek(mut self: std::pin::Pin<&mut Self>, position: SeekFrom) -> io::Result<()> {
        std::pin::Pin::new(self.file.as_mut().unwrap()).start_seek(position)
    }
    fn poll_complete(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<io::Result<u64>> {
        let result = std::pin::Pin::new(self.file.as_mut().unwrap()).poll_complete(cx);
        if let std::task::Poll::Ready(Ok(position)) = result {
            self.position = position;
        }
        result
    }
}

impl Drop for SnapshotFile {
    fn drop(&mut self) {
        let file = self.file.take().unwrap();
        let guard = self.guard.take();
        match file.try_into_std() {
            Ok(file) => {
                drop(file);
                drop(guard);
            }
            Err(file) => {
                if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                    runtime.spawn(async move {
                        drop(file.into_std().await);
                        drop(guard);
                    });
                } else {
                    drop(file);
                    std::mem::forget(guard);
                }
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotResourceReport {
    pub limits: SnapshotLimits,
    pub reserved_bytes: u64,
    pub peak_reserved_bytes: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_budget_is_aggregate_and_leases_survive_shared_owners() -> anyhow::Result<()> {
        let root = crate::test::common::unique_test_path("snapshot_quota");
        std::fs::create_dir_all(&root)?;
        let resources = SnapshotResources::new(SnapshotLimits {
            max_snapshot_bytes: MAX_INLINE_BYTES,
            max_temporary_bytes: MAX_INLINE_BYTES,
        })
        .unwrap();
        let path = root.join("temporary");
        std::fs::write(&path, b"data")?;
        let first = SnapshotPath::new(
            path.clone(),
            resources.reserve(MAX_INLINE_BYTES, &root)?,
            true,
        );
        let retained = first.clone();
        assert!(resources.reserve(1, &root).is_err());
        drop(first);
        assert_eq!(resources.used(), MAX_INLINE_BYTES);
        assert!(path.exists());
        retained.shrink(4)?;
        assert_eq!(resources.used(), 4);
        assert!(retained.shrink(5).is_err());
        drop(retained);
        assert_eq!(resources.used(), 0);
        assert!(!path.exists());
        assert!(resources.reserve_existing(u64::MAX).is_err());
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn snapshot_cancelled_file_io_keeps_quota_until_blocking_write_finishes() -> anyhow::Result<()>
    {
        use tokio::io::AsyncWriteExt;
        let root = crate::test::common::unique_test_path("snapshot_pending_write");
        std::fs::create_dir_all(&root)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(1)
            .build()?;
        runtime.block_on(async {
            let resources = SnapshotResources::new(SnapshotLimits::default()).unwrap();
            let path = root.join("pending");
            let file = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path)?;
            let guard = SnapshotPath::new(path.clone(), resources.reserve(1024, &root)?, true);
            let mut file = SnapshotFile::new(tokio::fs::File::from_std(file), guard, 1024);
            let (release, gate) = std::sync::mpsc::channel();
            let (started, ready) = tokio::sync::oneshot::channel();
            let blocking = tokio::task::spawn_blocking(move || {
                started.send(()).unwrap();
                gate.recv().unwrap();
            });
            ready.await?;
            file.write_all(b"pending-write").await?;
            drop(file);
            tokio::task::yield_now().await;
            assert_eq!(resources.used(), 1024);
            assert!(path.exists());
            release.send(())?;
            blocking.await?;
            tokio::time::timeout(std::time::Duration::from_secs(2), async {
                while resources.used() != 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                }
            })
            .await?;
            assert!(!path.exists());
            Ok::<_, anyhow::Error>(())
        })?;
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test]
    async fn snapshot_receive_limits_writes_and_keeps_reservation_until_last_handle()
    -> anyhow::Result<()> {
        use tokio::io::{AsyncSeekExt, AsyncWriteExt};
        let root = crate::test::common::unique_test_path("snapshot_receive_quota");
        let resources = SnapshotResources::new(SnapshotLimits {
            max_snapshot_bytes: MAX_INLINE_BYTES,
            max_temporary_bytes: MAX_INLINE_BYTES,
        })
        .unwrap();
        let manager =
            crate::state_machine::SnapshotManager::with_resources(root.clone(), resources.clone());
        let mut incoming = manager.begin_receiving_snapshot().await?;
        assert!(manager.begin_receiving_snapshot().await.is_err());
        incoming.seek(SeekFrom::Start(MAX_INLINE_BYTES - 1)).await?;
        incoming.write_all(&[1]).await?;
        assert!(incoming.write_all(&[2]).await.is_err());
        incoming.flush().await?;
        assert_eq!(incoming.metadata().await?.len(), MAX_INLINE_BYTES);
        let retained = incoming.try_clone().await?;
        drop(incoming);
        assert_eq!(resources.used(), MAX_INLINE_BYTES);
        drop(retained);
        assert_eq!(resources.used(), 0);
        assert_eq!(std::fs::read_dir(root.join("snapshots"))?.count(), 0);
        drop(manager.begin_receiving_snapshot().await?);
        assert_eq!(resources.used(), 0);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
}
