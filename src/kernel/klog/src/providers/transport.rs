use super::CredentialProvider;
use crate::KNodeId;
use crate::auth::{KLogAccess, KLogHttpError, KLogSigner};
use async_trait::async_trait;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{Instant, timeout_at};

#[derive(Clone, Debug)]
pub struct RequestContext {
    pub recipient: Option<KNodeId>,
    pub access: KLogAccess,
    pub deadline: Instant,
}

#[async_trait]
pub trait PeerTransport: Send + Sync {
    async fn send(
        &self,
        request: reqwest::Request,
        context: RequestContext,
    ) -> Result<reqwest::Response, KLogHttpError>;
}

pub struct HttpTransport {
    client: reqwest::Client,
}

impl HttpTransport {
    pub fn new(client: reqwest::Client) -> Self {
        Self { client }
    }
}

#[async_trait]
impl PeerTransport for HttpTransport {
    async fn send(
        &self,
        request: reqwest::Request,
        _context: RequestContext,
    ) -> Result<reqwest::Response, KLogHttpError> {
        Ok(self.client.execute(request).await?)
    }
}

#[derive(Clone)]
pub struct KLogRequestClient {
    builder: reqwest::Client,
    credentials: Option<Arc<dyn CredentialProvider>>,
    transport: Arc<dyn PeerTransport>,
    timeout: Duration,
}

impl Default for KLogRequestClient {
    fn default() -> Self {
        Self::new(
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("Build HTTP client"),
        )
    }
}

impl KLogRequestClient {
    pub fn new(client: reqwest::Client) -> Self {
        Self {
            builder: client.clone(),
            credentials: None,
            transport: Arc::new(HttpTransport::new(client)),
            timeout: Duration::from_secs(30),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_signer(self, signer: KLogSigner) -> Self {
        self.with_credentials(Arc::new(signer))
    }

    pub fn with_credentials(mut self, credentials: Arc<dyn CredentialProvider>) -> Self {
        self.credentials = Some(credentials);
        self
    }

    pub fn with_transport(mut self, transport: Arc<dyn PeerTransport>) -> Self {
        self.transport = transport;
        self
    }

    pub fn principal(&self) -> Option<&str> {
        self.credentials
            .as_ref()
            .map(|credentials| credentials.principal())
    }

    pub fn get(&self, url: impl reqwest::IntoUrl) -> reqwest::RequestBuilder {
        self.builder.get(url)
    }

    pub fn post(&self, url: impl reqwest::IntoUrl) -> reqwest::RequestBuilder {
        self.builder.post(url)
    }

    pub async fn sign_request(
        &self,
        request: &mut reqwest::Request,
        recipient: Option<KNodeId>,
        deadline: Instant,
    ) -> Result<(), KLogHttpError> {
        let Some(credentials) = &self.credentials else {
            return Ok(());
        };
        timeout_at(deadline, async {
            let lease = credentials.acquire(deadline).await?;
            let valid = || {
                if lease.principal() != credentials.principal()
                    || lease
                        .expires_at()
                        .is_some_and(|end| jsonwebtoken::get_current_timestamp() >= end)
                {
                    Err(KLogHttpError::Auth(
                        "Credential identity changed or lease expired".into(),
                    ))
                } else {
                    Ok(())
                }
            };
            valid()?;
            lease.sign_request(request, recipient).await?;
            valid()
        })
        .await
        .map_err(|_| KLogHttpError::Deadline)?
    }

    pub async fn send(
        &self,
        builder: reqwest::RequestBuilder,
        recipient: Option<KNodeId>,
        access: KLogAccess,
    ) -> Result<reqwest::Response, KLogHttpError> {
        self.execute(builder.build()?, recipient, access).await
    }

    pub async fn execute(
        &self,
        mut request: reqwest::Request,
        recipient: Option<KNodeId>,
        access: KLogAccess,
    ) -> Result<reqwest::Response, KLogHttpError> {
        let deadline = Instant::now() + request.timeout().copied().unwrap_or(self.timeout);
        timeout_at(deadline, async {
            self.sign_request(&mut request, recipient, deadline).await?;
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .filter(|d| !d.is_zero())
                .ok_or(KLogHttpError::Deadline)?;
            *request.timeout_mut() = Some(remaining);
            self.transport
                .send(
                    request,
                    RequestContext {
                        recipient,
                        access,
                        deadline,
                    },
                )
                .await
        })
        .await
        .map_err(|_| KLogHttpError::Deadline)?
    }
}
