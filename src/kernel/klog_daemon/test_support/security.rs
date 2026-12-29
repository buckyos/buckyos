use klog::auth::{KLogPrincipal, KLogRole, KLogSecurityConfig, KLogSigner};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

#[derive(Clone)]
struct Key {
    did: String,
    pem: String,
}
static KEYS: OnceLock<Mutex<HashMap<usize, Key>>> = OnceLock::new();
static PORTS: OnceLock<Mutex<HashMap<u16, (KLogSigner, u64)>>> = OnceLock::new();

fn key(id: usize) -> Key {
    KEYS.get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap()
        .entry(id)
        .or_insert_with(|| {
            let (pem, jwk) = name_lib::generate_ed25519_key_pair();
            Key {
                did: name_lib::get_device_did_from_ed25519_jwk(&jwk).unwrap(),
                pem,
            }
        })
        .clone()
}

pub fn signer(cluster: &str, bootstrap: u64, key_id: usize) -> KLogSigner {
    let key = key(key_id);
    KLogSigner::from_pem(key.did.clone(), key.pem.as_bytes(), cluster, bootstrap).unwrap()
}

pub fn configure(
    path: &Path,
    cluster: &str,
    bootstrap: u64,
    node: u64,
    ports: [u16; 4],
    node_count: usize,
) -> Result<String, String> {
    let local_key = key(node as usize + 1000);
    let private_key_file = path.with_extension("pem");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    use std::io::Write;
    options
        .open(&private_key_file)
        .and_then(|mut file| file.write_all(local_key.pem.as_bytes()))
        .map_err(|e| e.to_string())?;
    let mut principals: Vec<_> = (1..=node_count)
        .map(|id| KLogPrincipal {
            did: key(id + 1000).did,
            node_id: Some(id as u64),
            roles: BTreeSet::from([KLogRole::Node]),
        })
        .collect();
    for (id, roles) in [
        (0, vec![KLogRole::Admin, KLogRole::Read, KLogRole::Write]),
        (33, vec![KLogRole::Read]),
        (34, vec![KLogRole::Write]),
    ] {
        principals.push(KLogPrincipal {
            did: key(id).did,
            node_id: None,
            roles: roles.into_iter().collect(),
        });
    }
    let config = KLogSecurityConfig {
        replay: Default::default(),
        local_did: local_key.did,
        private_key_file,
        principals,
    };
    let mut registry = PORTS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap();
    for (index, port) in ports.into_iter().enumerate() {
        registry.insert(
            port,
            (
                signer(
                    cluster,
                    bootstrap,
                    if index <= 1 { node as usize + 1000 } else { 0 },
                ),
                node,
            ),
        );
    }
    toml::to_string(&std::collections::BTreeMap::from([("security", config)]))
        .map(|value| format!("\n{value}"))
        .map_err(|e| e.to_string())
}

pub fn credentials(port: u16) -> (KLogSigner, u64) {
    PORTS
        .get()
        .expect("security fixture registry")
        .lock()
        .unwrap()
        .get(&port)
        .unwrap_or_else(|| panic!("No credentials for test port {port}"))
        .clone()
}

#[allow(dead_code)]
pub fn register_forwarded_port(local: u16, remote: u16) {
    let credential = credentials(remote);
    PORTS
        .get()
        .unwrap()
        .lock()
        .unwrap()
        .insert(local, credential);
}

pub fn rpc_client(endpoint: &str, request_node_id: u64) -> klog::rpc::KLogClient {
    let port = reqwest::Url::parse(&format!("http://{endpoint}"))
        .unwrap()
        .port()
        .unwrap();
    let (signer, node) = credentials(port);
    klog::rpc::KLogClient::from_daemon_addr(endpoint, request_node_id).with_signer(signer, node)
}

pub trait SignedTestRequest {
    async fn send_signed(self) -> Result<reqwest::Response, reqwest::Error>;
}

impl SignedTestRequest for reqwest::RequestBuilder {
    async fn send_signed(self) -> Result<reqwest::Response, reqwest::Error> {
        let (client, request) = self.build_split();
        let mut request = request?;
        let (signer, node) = credentials(request.url().port().expect("test endpoint port"));
        signer
            .sign_request(&mut request, Some(node))
            .expect("sign test request");
        client.execute(request).await
    }
}

#[allow(dead_code)]
pub fn write_admin_config(
    path: &Path,
    endpoint: &str,
    node: u64,
    cluster: &str,
    key_id: usize,
) -> Result<(), String> {
    let key = key(key_id);
    let key_file = path.with_extension("pem");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    use std::io::Write;
    options
        .open(&key_file)
        .and_then(|mut f| f.write_all(key.pem.as_bytes()))
        .map_err(|e| e.to_string())?;
    let local_did = key.did;
    let private_key_file = key_file.to_str().unwrap();
    let config = toml::toml! {
        endpoint = endpoint
        node_id = node
        cluster_id = cluster
        bootstrap_node_id = 1
        local_did = local_did
        private_key_file = private_key_file
    };
    std::fs::write(path, toml::to_string(&config).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}
