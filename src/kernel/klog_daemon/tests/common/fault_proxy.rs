use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::{JoinHandle, JoinSet};

pub struct RaftProxy {
    enabled: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl RaftProxy {
    pub async fn start(port: u16, target: u16) -> Result<Self, String> {
        let listener = TcpListener::bind(("127.0.0.1", port))
            .await
            .map_err(|e| e.to_string())?;
        let (enabled, mut state) = watch::channel(true);
        let task = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    change = state.changed() => {
                        if change.is_err() { break; }
                        connections.abort_all();
                    }
                    incoming = listener.accept() => {
                        let Ok((mut source, _)) = incoming else { break; };
                        if !*state.borrow() { continue; }
                        connections.spawn(async move {
                            if let Ok(mut destination) = TcpStream::connect(("127.0.0.1", target)).await {
                                let _ = tokio::io::copy_bidirectional(&mut source, &mut destination).await;
                            }
                        });
                    }
                    _ = connections.join_next(), if !connections.is_empty() => {}
                }
            }
        });
        Ok(Self { enabled, task })
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.send_replace(enabled);
    }
}

impl Drop for RaftProxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub struct LostResponseProxy {
    pub port: u16,
    pub posts: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    task: JoinHandle<()>,
}

impl LostResponseProxy {
    pub async fn start(target: u16) -> Result<Self, String> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let posts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = posts.clone();
        let task = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    incoming = listener.accept() => {
                        let Ok((mut source, _)) = incoming else { break; };
                        let counter = counter.clone();
                        connections.spawn(async move {
                            let transfer = async {
                                let mut request = Vec::new();
                                loop {
                                    if request.len() > 16 * 1024 { return; }
                                    let Ok(byte) = source.read_u8().await else { return; };
                                    request.push(byte);
                                    if request.ends_with(b"\r\n\r\n") { break; }
                                }
                                let drop_reply = request.starts_with(b"POST ");
                                if drop_reply { counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst); }
                                request.truncate(request.len() - 2);
                                request.extend_from_slice(b"Connection: close\r\n\r\n");
                                let Ok(mut destination) = TcpStream::connect(("127.0.0.1", target)).await else { return; };
                                if destination.write_all(&request).await.is_err() { return; }
                                let mut reply = Vec::new();
                                if destination.take(1024 * 1024).read_to_end(&mut reply).await.is_err() { return; }
                                if !drop_reply { let _ = source.write_all(&reply).await; }
                            };
                            let _ = tokio::time::timeout(std::time::Duration::from_secs(6), transfer).await;
                        });
                    }
                    _ = connections.join_next(), if !connections.is_empty() => {}
                }
            }
        });
        Ok(Self { port, posts, task })
    }
}

impl Drop for LostResponseProxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}
