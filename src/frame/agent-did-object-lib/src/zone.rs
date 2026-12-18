//! The current Zone as object reads see it: the gateway origin `obj://` endpoints are built on, the Zone host, the
//! data root behind `cyfs:///` paths, and the caller's session token, sent only to the Zone's own origins
//! (agent-object-url TODO §6 第 3 段).

use std::net::{SocketAddr, ToSocketAddrs};
use std::path::PathBuf;

use async_trait::async_trait;
use url::Url;

#[async_trait]
pub trait ZoneAccess: Send + Sync {
    /// The gateway origin of this process (`http://<node gateway>:3180`), `None` outside a Zone.
    fn gateway_origin(&self) -> Option<String>;
    /// The Zone hostname (`cyfs://<zone>/` of this Zone, the Zone's https origins).
    fn zone_host(&self) -> Option<String>;
    /// `$BUCKYOS_ROOT/data`: DFS paths are files below it.
    fn data_root(&self) -> PathBuf;
    async fn session_token(&self) -> Option<String>;
    async fn https_gateway(&self, _target: &Url) -> Option<SocketAddr> {
        None
    }
}

/// The process's BuckyOS runtime: an Agent's container, a zone service, the dev CLI run inside one.
pub struct RuntimeZoneAccess;

/// Tool processes can receive an endpoint and a scoped token from their parent.
/// The Loader is an AppService and uses its own registered gateway and session together.
fn tool_endpoint() -> Option<std::ffi::OsString> {
    if buckyos_api::get_buckyos_api_runtime()
        .is_ok_and(|r| r.runtime_type == buckyos_api::BuckyOSRuntimeType::AppService)
    {
        return None;
    }
    std::env::var_os("BUCKYOS_TOOL_ENDPOINT")
}

fn tool_token() -> Option<String> {
    std::env::var("BUCKYOS_APPCLIENT_SESSION_TOKEN")
        .ok()
        .filter(|token| !token.trim().is_empty())
}

fn tool_zone_document(endpoint: &str, host: &str, config: &str) -> Option<name_lib::ZoneDocument> {
    if !matches!(
        host,
        "127.0.0.1" | "host.docker.internal" | "host.wslc.internal"
    ) || endpoint.strip_suffix('/').unwrap_or(endpoint)
        != format!("http://{host}:{}", buckyos_api::DEFAULT_NODE_GATEWAY_PORT)
    {
        return None;
    }
    serde_json::from_str::<buckyos_api::ZoneConfig>(config)
        .ok()?
        .zone_document()
        .ok()
}

pub(crate) fn tool_gateway() -> Option<(name_lib::ZoneDocument, String)> {
    tool_token()?;
    let host = std::env::var("BUCKYOS_HOST_GATEWAY").ok()?;
    let zone = tool_zone_document(
        tool_endpoint()?.to_str()?,
        &host,
        &std::env::var("BUCKYOS_ZONE_CONFIG").ok()?,
    )?;
    Some((zone, host))
}

#[async_trait]
impl ZoneAccess for RuntimeZoneAccess {
    fn gateway_origin(&self) -> Option<String> {
        if let Some(endpoint) = tool_endpoint() {
            return Some(
                web_endpoint(endpoint.to_str()?)?
                    .origin()
                    .ascii_serialization(),
            );
        }
        let runtime = buckyos_api::get_buckyos_api_runtime().ok()?;
        Some(format!(
            "http://{}:{}",
            runtime.get_local_gateway_host(),
            runtime.node_gateway_port
        ))
    }

    fn zone_host(&self) -> Option<String> {
        let document = if let Some(endpoint) = tool_endpoint() {
            let url = web_endpoint(endpoint.to_str()?)?;
            if url.scheme() == "https" {
                return url.host_str().map(str::to_owned);
            }
            tool_gateway()?.0
        } else {
            let runtime = buckyos_api::get_buckyos_api_runtime().ok()?;
            runtime.get_zone_config()?.zone_document().ok()?
        };
        let host = buckyos_api::zone_document_hostname(&document).to_ascii_lowercase();
        matches!(url::Host::parse(&host), Ok(url::Host::Domain(ref domain)) if *domain == host)
            .then_some(host)
    }

    async fn https_gateway(&self, target: &Url) -> Option<SocketAddr> {
        let target = target.clone();
        tokio::task::spawn_blocking(move || {
            let host = crate::local_gateway::trusted_gateway_host(&target)?;
            (host.as_str(), 443).to_socket_addrs().ok()?.next()
        })
        .await
        .ok()?
    }

    fn data_root(&self) -> PathBuf {
        buckyos_kit::get_buckyos_root_dir().join("data")
    }

    async fn session_token(&self) -> Option<String> {
        if tool_endpoint().is_some() {
            return tool_token();
        }
        let runtime = buckyos_api::get_buckyos_api_runtime().ok()?;
        let _ = runtime.renew_token_from_verify_hub().await;
        Some(runtime.get_session_token().await).filter(|token| !token.is_empty())
    }
}

fn web_endpoint(endpoint: &str) -> Option<Url> {
    let url = Url::parse(endpoint).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.host_str().is_none()
    {
        return None;
    }
    Some(url)
}

/// An origin of this Zone: the gateway origin, the Zone host or one of its subdomains.
pub fn is_zone_url(zone: &dyn ZoneAccess, url: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    if let Some(origin) = zone.gateway_origin() {
        if Url::parse(&origin).is_ok_and(|o| o.origin() == parsed.origin()) {
            return true;
        }
    }
    let (Some(host), Some(zone_host)) = (parsed.host_str(), zone.zone_host()) else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    parsed.scheme() == "https"
        && parsed.port().is_none()
        && (host == zone_host || host.ends_with(&format!(".{zone_host}")))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn only_the_injected_node_gateway_can_use_the_zone_document() {
        let doc = serde_json::json!({
            "id": "did:web:test.example", "hostname": "published.zone.test",
            "owner": "did:web:owner.test", "oods": ["ood1"], "boot_jwt": "",
            "authentication": [], "verificationMethod": [], "iat": 1, "exp": 4102444800u64
        });
        let config = buckyos_api::ZoneConfig::new(doc.to_string());
        let config = serde_json::to_string(&config).unwrap();
        for host in ["127.0.0.1", "host.docker.internal", "host.wslc.internal"] {
            let endpoint = format!("http://{host}:3180/");
            let zone = tool_zone_document(&endpoint, host, &config).unwrap();
            assert_eq!(
                buckyos_api::zone_document_hostname(&zone),
                "published.zone.test"
            );
            assert!(tool_zone_document(&endpoint, host, "{}").is_none());
        }
        for endpoint in [
            "http://host.docker.internal:3181",
            "http://host.docker.internal:3180/path",
            "http://host.docker.internal:3180?zone=other",
            "http://host.docker.internal:3180#other",
            "http://user@host.docker.internal:3180",
            "http://127.0.0.1:3180",
            "https://host.docker.internal:3180",
        ] {
            assert!(tool_zone_document(endpoint, "host.docker.internal", &config).is_none());
        }
        assert!(tool_zone_document("http://other.test:3180", "other.test", &config).is_none());
    }

    pub struct TestZone {
        pub origin: Option<String>,
        pub data_root: PathBuf,
    }

    #[async_trait]
    impl ZoneAccess for TestZone {
        fn gateway_origin(&self) -> Option<String> {
            self.origin.clone()
        }
        fn zone_host(&self) -> Option<String> {
            Some("test.buckyos.io".to_string())
        }
        fn data_root(&self) -> PathBuf {
            self.data_root.clone()
        }
        async fn session_token(&self) -> Option<String> {
            Some("token-1".to_string())
        }
    }

    #[test]
    fn only_zone_origins_get_the_session() {
        let zone = TestZone {
            origin: Some("http://host.docker.internal:3180".to_string()),
            data_root: PathBuf::from("/opt/buckyos/data"),
        };
        assert!(is_zone_url(
            &zone,
            "http://host.docker.internal:3180/kapi/msg-center/obj"
        ));
        assert!(is_zone_url(
            &zone,
            "https://test.buckyos.io/home/alice/feed"
        ));
        assert!(is_zone_url(&zone, "https://aiws-1.test.buckyos.io/x"));
        assert!(!is_zone_url(&zone, "http://test.buckyos.io/x"));
        assert!(!is_zone_url(&zone, "https://eviltest.buckyos.io/x"));
        assert!(is_zone_url(&zone, "https://test.buckyos.io:443/x"));
        assert!(!is_zone_url(&zone, "https://test.buckyos.io:8443/x"));
        assert!(!is_zone_url(&zone, "https://aiws-1.test.buckyos.io:8443/x"));
        assert!(!is_zone_url(&zone, "https://other@test.buckyos.io/x"));
        let secure_gateway = TestZone {
            origin: Some("https://gateway.test.buckyos.io:8443".into()),
            data_root: Default::default(),
        };
        assert!(is_zone_url(
            &secure_gateway,
            "https://gateway.test.buckyos.io:8443/path"
        ));
        assert!(!is_zone_url(
            &secure_gateway,
            "https://gateway.test.buckyos.io:8444/path"
        ));
        assert!(!is_zone_url(&zone, "https://example.com/x"));
        assert!(!is_zone_url(&zone, "http://host.docker.internal:8080/x"));
    }
}
