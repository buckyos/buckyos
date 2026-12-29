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

type UpstreamReplies = std::sync::Arc<std::sync::Mutex<Vec<(u16, Vec<u8>)>>>;

pub struct LostResponseProxy {
    pub port: u16,
    pub posts: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    pub replies: UpstreamReplies,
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
        let replies = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let observed = replies.clone();
        let task = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    incoming = listener.accept() => {
                        let Ok((mut source, _)) = incoming else { break; };
                        let counter = counter.clone();
                        let observed = observed.clone();
                        connections.spawn(async move {
                            let transfer = async {
                                let mut request = Vec::new();
                                loop {
                                    if request.len() > 16 * 1024 { return; }
                                    let Ok(byte) = source.read_u8().await else { return; };
                                    request.push(byte);
                                    if request.ends_with(b"\r\n\r\n") { break; }
                                }
                                let Ok(headers) = std::str::from_utf8(&request) else { return; };
                                let mut lines = headers.split("\r\n");
                                let mut first = lines.next().unwrap_or_default().split_whitespace();
                                let (Some(method), Some(path)) = (first.next(), first.next()) else { return; };
                                let Ok(method) = reqwest::Method::from_bytes(method.as_bytes()) else { return; };
                                let drop_reply = method == reqwest::Method::POST;
                                let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
                                let mut upstream = client.request(method, format!("http://127.0.0.1:{target}{path}"));
                                let mut length = 0;
                                for line in lines.filter(|line| !line.is_empty()) {
                                    let Some((name, value)) = line.split_once(':') else { return; };
                                    let value = value.trim();
                                    if name.eq_ignore_ascii_case("transfer-encoding") { return; }
                                    if name.eq_ignore_ascii_case("content-length") {
                                        let Ok(size) = value.parse::<usize>() else { return; };
                                        length = size;
                                    } else if !name.eq_ignore_ascii_case("connection") && !name.eq_ignore_ascii_case("host") {
                                        upstream = upstream.header(name, value);
                                    }
                                }
                                if length > 1024 * 1024 { return; }
                                let mut body = vec![0; length];
                                if source.read_exact(&mut body).await.is_err() { return; }
                                if drop_reply { counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst); }
                                let Ok(mut response) = upstream.body(body).send().await else { return; };
                                let status = response.status().as_u16();
                                let mut reply = Vec::new();
                                loop {
                                    match response.chunk().await {
                                        Ok(Some(chunk)) if reply.len() + chunk.len() <= 1024 * 1024 => reply.extend_from_slice(&chunk),
                                        Ok(None) => break,
                                        _ => return,
                                    }
                                }
                                if drop_reply {
                                    observed.lock().unwrap().push((status, reply));
                                } else {
                                    let header = format!("HTTP/1.1 {status} Response\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", reply.len());
                                    let _ = source.write_all(header.as_bytes()).await;
                                    let _ = source.write_all(&reply).await;
                                }
                            };
                            let _ = tokio::time::timeout(std::time::Duration::from_secs(6), transfer).await;
                        });
                    }
                    _ = connections.join_next(), if !connections.is_empty() => {}
                }
            }
        });
        Ok(Self {
            port,
            posts,
            replies,
            task,
        })
    }
}

impl Drop for LostResponseProxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}
