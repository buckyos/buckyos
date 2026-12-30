use crate::KNodeId;
use crate::auth::{KLogHttpError, KLogSigner};
use async_trait::async_trait;
use std::sync::Arc;
use tokio::time::Instant;

#[async_trait]
pub trait CredentialLease: Send + Sync {
    fn principal(&self) -> &str;
    fn expires_at(&self) -> Option<u64>;
    async fn sign_request(
        &self,
        request: &mut reqwest::Request,
        recipient: Option<KNodeId>,
    ) -> Result<(), KLogHttpError>;
}

#[async_trait]
pub trait CredentialProvider: Send + Sync {
    fn principal(&self) -> &str;
    async fn acquire(&self, deadline: Instant) -> Result<Arc<dyn CredentialLease>, KLogHttpError>;
}

#[async_trait]
impl CredentialLease for KLogSigner {
    fn principal(&self) -> &str {
        self.did()
    }

    fn expires_at(&self) -> Option<u64> {
        None
    }

    async fn sign_request(
        &self,
        request: &mut reqwest::Request,
        recipient: Option<KNodeId>,
    ) -> Result<(), KLogHttpError> {
        KLogSigner::sign_request(self, request, recipient).map_err(KLogHttpError::Auth)
    }
}

#[async_trait]
impl CredentialProvider for KLogSigner {
    fn principal(&self) -> &str {
        self.did()
    }

    async fn acquire(&self, _deadline: Instant) -> Result<Arc<dyn CredentialLease>, KLogHttpError> {
        Ok(Arc::new(self.clone()))
    }
}
