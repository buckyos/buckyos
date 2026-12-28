use async_trait::async_trait;
use buckyos_api::{
    bucket_error_code, get_buckyos_api_runtime, verify_nfs_session_token, BucketClient, BucketKey,
    Event, NfsSessionClaims, SharedKEventRingBuffer, TokenPrincipalKind, KEVENT_SERVICE_MAIN_PORT,
    KEVENT_SERVICE_NATIVE_PORT, NFS_SERVER_SERVICE_NAME,
};
use buckyos_http_server::Runner;
use kevent::{
    run_native_tcp_server, BucketKeyGate, BucketKeyHub, KEventHttpServer, KEventService, Refusal,
};
use log::{debug, error, info};
use std::io;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;

use crate::domain::runtime::{DomainRuntime, NODE_DAEMON_RPC_PATH};

const SHARED_RING_DRAIN_BATCH: usize = 128;
#[cfg(target_os = "linux")]
const SHARED_RING_WAIT_TIMEOUT_MS: u64 = 500;
#[cfg(not(target_os = "linux"))]
const SHARED_RING_WAIT_TIMEOUT_MS: u64 = 1;

fn unavailable(error: impl std::fmt::Display) -> Refusal {
    Refusal::Unavailable(error.to_string())
}

/// Verify Hub answers for the login, nfs-server for the keys.
struct ZoneBucketKeyGate;

impl ZoneBucketKeyGate {
    async fn claims(token: &str) -> Result<NfsSessionClaims, Refusal> {
        get_buckyos_api_runtime().map_err(unavailable)?;
        verify_nfs_session_token(token, None)
            .await
            .map_err(|error| {
                debug!("bucket keys: refused token: {error}");
                Refusal::Unauthenticated
            })
    }
}

#[async_trait]
impl BucketKeyGate for ZoneBucketKeyGate {
    async fn check_subscriber(&self, token: &str, keys: &[BucketKey]) -> Result<u64, Refusal> {
        let claims = Self::claims(token).await?;
        if !matches!(
            claims.principal_kind,
            TokenPrincipalKind::User | TokenPrincipalKind::App
        ) {
            return Err(Refusal::Forbidden);
        }
        let expires_at = claims.exp.ok_or(Refusal::Unauthenticated)?;
        let runtime = get_buckyos_api_runtime().map_err(unavailable)?;
        let verify_hub = runtime.get_verify_hub_client().await.map_err(unavailable)?;
        if !verify_hub
            .session_active(token)
            .await
            .map_err(unavailable)?
        {
            return Err(Refusal::Unauthenticated);
        }
        let url = runtime
            .get_zone_service_url(NFS_SERVER_SERVICE_NAME, false)
            .await
            .map_err(unavailable)?;
        let nfs = BucketClient::new(kRPC::kRPC::new(&url, Some(token.to_string())));
        match nfs.check_key_events(keys).await {
            Ok(true) => Ok(expires_at),
            Ok(false) => Err(Refusal::Forbidden),
            Err(error)
                if matches!(
                    bucket_error_code(&error),
                    Some("permission_denied" | "invalid_argument")
                ) =>
            {
                Err(Refusal::Forbidden)
            }
            Err(error) => Err(unavailable(error)),
        }
    }

    async fn check_publisher(&self, token: &str) -> Result<(), Refusal> {
        let claims = Self::claims(token).await?;
        let service = matches!(
            claims.principal_kind,
            TokenPrincipalKind::System | TokenPrincipalKind::Device
        );
        if service && claims.authorization_key == format!("system:{NFS_SERVER_SERVICE_NAME}") {
            Ok(())
        } else {
            Err(Refusal::Forbidden)
        }
    }
}

pub async fn start_node_kevent_service(
    service: Arc<KEventService>,
    domain_runtime: Arc<DomainRuntime>,
) {
    info!(
        "start kevent service on http port {} and native tcp port {} for source_node={}",
        KEVENT_SERVICE_MAIN_PORT,
        KEVENT_SERVICE_NATIVE_PORT,
        service.source_node()
    );

    match SharedKEventRingBuffer::open() {
        Ok(shared_ring) => {
            let shared_ring = Arc::new(shared_ring);
            service.set_shared_ring(shared_ring.clone()).await;
            start_shared_ring_importer(service.clone(), shared_ring);
        }
        Err(err) => {
            error!("kevent shared ring disabled: {}", err);
        }
    }

    let http_server = Arc::new(
        KEventHttpServer::new(service.clone())
            .with_bucket_keys(BucketKeyHub::new(Arc::new(ZoneBucketKeyGate))),
    );
    let runner = Runner::new(KEVENT_SERVICE_MAIN_PORT);

    let add_result = runner.add_http_server("/kapi/kevent".to_string(), http_server);
    if let Err(err) = add_result {
        error!("Failed to add kevent http server: {}", err);
        return;
    }
    if let Err(err) = runner.add_http_server(NODE_DAEMON_RPC_PATH.to_string(), domain_runtime) {
        error!("Failed to add node_daemon http server: {}", err);
        return;
    }

    let native_service = service.clone();
    tokio::spawn(async move {
        if let Err(err) = start_native_tcp_server(native_service).await {
            error!("kevent native tcp server stopped: {}", err);
        }
    });

    if let Err(err) = runner.run().await {
        error!("kevent server stopped: {:?}", err);
    }
}

fn start_shared_ring_importer(
    service: Arc<KEventService>,
    shared_ring: Arc<SharedKEventRingBuffer>,
) {
    shared_ring.prime_cursors();

    let runtime_handle = tokio::runtime::Handle::current();
    if let Err(err) = std::thread::Builder::new()
        .name("kevent-shared-ring-import".to_string())
        .spawn(move || loop {
            let seq_before = shared_ring.load_notify_seq();
            let events = shared_ring.drain_events::<Event>(SHARED_RING_DRAIN_BATCH);

            if !events.is_empty() {
                let service = service.clone();
                runtime_handle.spawn(async move {
                    for event in events {
                        if let Err(err) = service.publish_external_global(event).await {
                            error!("kevent shared ring import failed: {}", err);
                        }
                    }
                });
            }

            shared_ring.wait_for_events(
                seq_before,
                Duration::from_millis(SHARED_RING_WAIT_TIMEOUT_MS),
            );
        })
    {
        error!(
            "failed to start kevent shared ring importer thread: {}",
            err
        );
    }
}

async fn start_native_tcp_server(service: Arc<KEventService>) -> io::Result<()> {
    let addr = format!("0.0.0.0:{}", KEVENT_SERVICE_NATIVE_PORT);
    let listener = TcpListener::bind(&addr).await?;
    info!("kevent native tcp listener bound at {}", addr);
    run_native_tcp_server(service, listener).await
}
