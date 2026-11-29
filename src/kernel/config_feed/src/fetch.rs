use std::time::Duration;

use async_trait::async_trait;
use reqwest::header::HeaderMap;

use crate::error::{invalid, Result};

pub const DEFAULT_FETCH_TIMEOUT: Duration = Duration::from_secs(60);
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
pub const DEFAULT_MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

#[async_trait]
pub trait Fetcher: Send + Sync {
    async fn get(&self, url: &str) -> std::result::Result<FetchResponse, String>;
}

/// Plain GET: no default headers, no cookies, no Referer, no Zone
/// credentials. Only the status and body are read, so `cyfs-*` response
/// headers never reach the verifier.
pub struct HttpFetcher {
    client: reqwest::Client,
    max_body_bytes: usize,
}

impl HttpFetcher {
    pub fn new() -> Result<Self> {
        Self::with_limits(DEFAULT_FETCH_TIMEOUT, DEFAULT_MAX_BODY_BYTES)
    }

    pub fn with_limits(timeout: Duration, max_body_bytes: usize) -> Result<Self> {
        let client = reqwest::Client::builder()
            .default_headers(HeaderMap::new())
            .referer(false)
            .redirect(reqwest::redirect::Policy::limited(5))
            .connect_timeout(DEFAULT_CONNECT_TIMEOUT.min(timeout))
            .timeout(timeout)
            .build()
            .map_err(|e| invalid(format!("build http client: {e}")))?;
        Ok(Self {
            client,
            max_body_bytes,
        })
    }
}

#[async_trait]
impl Fetcher for HttpFetcher {
    async fn get(&self, url: &str) -> std::result::Result<FetchResponse, String> {
        let mut response = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|e| format!("GET {url}: {e}"))?;
        let status = response.status().as_u16();
        if let Some(len) = response.content_length() {
            if len > self.max_body_bytes as u64 {
                return Err(format!(
                    "GET {url}: body of {len} bytes exceeds {} bytes",
                    self.max_body_bytes
                ));
            }
        }
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| format!("GET {url}: {e}"))?
        {
            if body.len() + chunk.len() > self.max_body_bytes {
                return Err(format!(
                    "GET {url}: body exceeds {} bytes",
                    self.max_body_bytes
                ));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(FetchResponse { status, body })
    }
}
