//! Finding file servers on the local network: every address of the networks
//! this node is on is asked whether it answers on the SMB port, and the ones
//! that do are asked for their NetBIOS name.

use futures::stream::{self, StreamExt};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

pub const SMB_PORT: u16 = 445;
/// A network wider than this is scanned as the /24 around this node's own address.
const MIN_PREFIX: u8 = 24;
const MAX_ADDRESSES: usize = 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_millis(500);
const NAME_TIMEOUT: Duration = Duration::from_millis(600);
const PARALLEL: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    pub address: Ipv4Addr,
    pub prefix: u8,
}

impl Network {
    pub fn cidr(&self) -> String {
        let prefix = self.prefix.clamp(MIN_PREFIX, 32);
        let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix as u32) };
        format!("{}/{}", Ipv4Addr::from(u32::from(self.address) & mask), prefix)
    }

    /// Host addresses of the network, without this node's own.
    pub fn hosts(&self) -> Vec<Ipv4Addr> {
        let prefix = self.prefix.clamp(MIN_PREFIX, 32) as u32;
        if prefix >= 31 {
            return Vec::new();
        }
        let own = u32::from(self.address);
        let mask = u32::MAX << (32 - prefix);
        let base = own & mask;
        (base + 1..base | !mask).filter(|a| *a != own).map(Ipv4Addr::from).collect()
    }
}

fn scannable(name: &str, addr: Ipv4Addr) -> bool {
    let virtual_bridge = ["docker", "br-", "veth", "virbr", "cni", "flannel", "tailscale", "utun", "tun", "wg"].iter().any(|p| name.starts_with(p));
    !virtual_bridge && addr.is_private() && !addr.is_loopback() && !addr.is_link_local()
}

/// The private IPv4 networks of this node's interfaces.
pub fn local_networks() -> Vec<Network> {
    let mut out: Vec<Network> = Vec::new();
    for (name, data) in sysinfo::Networks::new_with_refreshed_list().iter() {
        for net in data.ip_networks() {
            let IpAddr::V4(addr) = net.addr else { continue };
            let network = Network { address: addr, prefix: net.prefix };
            if scannable(name, addr) && !out.iter().any(|n| n.cidr() == network.cidr()) {
                out.push(network);
            }
        }
    }
    out.sort_by_key(|n| u32::from(n.address));
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub address: Ipv4Addr,
    pub name: Option<String>,
}

/// Addresses that accept a connection on `port`.
pub async fn probe(addresses: Vec<Ipv4Addr>, port: u16) -> Vec<Ipv4Addr> {
    let mut open: Vec<Ipv4Addr> = stream::iter(addresses)
        .map(|addr| async move {
            let connect = tokio::net::TcpStream::connect(SocketAddr::from((addr, port)));
            matches!(tokio::time::timeout(CONNECT_TIMEOUT, connect).await, Ok(Ok(_))).then_some(addr)
        })
        .buffer_unordered(PARALLEL)
        .filter_map(|found| async move { found })
        .collect()
        .await;
    open.sort_by_key(|a| u32::from(*a));
    open
}

/// NetBIOS node status request (RFC 1002 §4.2.17) for the wildcard name.
fn node_status_request(id: u16) -> Vec<u8> {
    let mut packet = Vec::with_capacity(50);
    packet.extend_from_slice(&id.to_be_bytes());
    packet.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
    packet.push(32);
    packet.extend_from_slice(b"CK");
    packet.extend(std::iter::repeat(b'A').take(30));
    packet.extend_from_slice(&[0, 0, 0x21, 0, 1]);
    packet
}

/// The computer name in a node status response: the first unique name with suffix 0x20 (file server), else 0x00.
pub fn parse_node_status(packet: &[u8]) -> Option<String> {
    // Header (12), the question name echoed back (34), type, class, ttl, rdlength (10), then the count.
    let count = *packet.get(56)? as usize;
    let mut workstation = None;
    for i in 0..count {
        let entry = packet.get(57 + i * 18..57 + (i + 1) * 18)?;
        let (suffix, group) = (entry[15], entry[16] & 0x80 != 0);
        if group || !matches!(suffix, 0x00 | 0x20) {
            continue;
        }
        let name = String::from_utf8_lossy(&entry[..15]).trim_end().to_string();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_graphic()) {
            continue;
        }
        if suffix == 0x20 {
            return Some(name);
        }
        workstation.get_or_insert(name);
    }
    workstation
}

async fn netbios_name(addr: Ipv4Addr) -> Option<String> {
    let socket = tokio::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.ok()?;
    socket.send_to(&node_status_request(rand::random()), (addr, 137)).await.ok()?;
    let mut buffer = [0u8; 1024];
    let (len, from) = tokio::time::timeout(NAME_TIMEOUT, socket.recv_from(&mut buffer)).await.ok()?.ok()?;
    (from.ip() == IpAddr::V4(addr)).then(|| parse_node_status(&buffer[..len])).flatten()
}

pub struct Discovery {
    pub networks: Vec<Network>,
    pub found: Vec<Found>,
    pub scanned: usize,
}

pub async fn discover() -> Discovery {
    let networks = local_networks();
    let mut addresses: Vec<Ipv4Addr> = networks.iter().flat_map(Network::hosts).collect();
    addresses.sort_by_key(|a| u32::from(*a));
    addresses.dedup();
    addresses.truncate(MAX_ADDRESSES);
    let scanned = addresses.len();
    let open = probe(addresses, SMB_PORT).await;
    let found = stream::iter(open)
        .map(|address| async move { Found { address, name: netbios_name(address).await } })
        .buffered(PARALLEL)
        .collect()
        .await;
    Discovery { networks, found, scanned }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn networks_are_scanned_as_at_most_a_slash_24() {
        let home = Network { address: Ipv4Addr::new(192, 168, 1, 8), prefix: 24 };
        let hosts = home.hosts();
        assert_eq!(hosts.len(), 253);
        assert_eq!((hosts[0], *hosts.last().unwrap()), (Ipv4Addr::new(192, 168, 1, 1), Ipv4Addr::new(192, 168, 1, 254)));
        assert!(!hosts.contains(&home.address));
        assert_eq!(home.cidr(), "192.168.1.0/24");

        let wide = Network { address: Ipv4Addr::new(10, 1, 2, 3), prefix: 8 };
        assert_eq!(wide.cidr(), "10.1.2.0/24");
        assert_eq!(wide.hosts().len(), 253);
        let small = Network { address: Ipv4Addr::new(192, 168, 5, 130), prefix: 30 };
        assert_eq!(small.hosts(), vec![Ipv4Addr::new(192, 168, 5, 129)]);
        assert!(Network { address: Ipv4Addr::new(192, 168, 5, 1), prefix: 32 }.hosts().is_empty());
    }

    #[test]
    fn only_real_private_interfaces_are_scanned() {
        assert!(scannable("vmbr0", Ipv4Addr::new(192, 168, 1, 8)));
        assert!(scannable("en0", Ipv4Addr::new(10, 0, 0, 4)));
        assert!(!scannable("docker0", Ipv4Addr::new(172, 17, 0, 1)));
        assert!(!scannable("eth0", Ipv4Addr::new(8, 8, 8, 8)));
        assert!(!scannable("lo", Ipv4Addr::new(127, 0, 0, 1)));
        assert!(!scannable("eth0", Ipv4Addr::new(169, 254, 3, 4)));
    }

    #[test]
    fn node_status_gives_the_file_server_name() {
        let mut packet = vec![0u8; 56];
        let entry = |name: &str, suffix: u8, group: bool| {
            let mut e = format!("{:<15}", name).into_bytes();
            e.push(suffix);
            e.extend_from_slice(&[if group { 0x84 } else { 0x04 }, 0]);
            e
        };
        packet.push(3);
        packet.extend(entry("WORKGROUP", 0x00, true));
        packet.extend(entry("MYNAS", 0x00, false));
        packet.extend(entry("MYNAS", 0x20, false));
        assert_eq!(parse_node_status(&packet).as_deref(), Some("MYNAS"));
        assert_eq!(parse_node_status(&packet[..60]), None);
        assert_eq!(node_status_request(7).len(), 50);
    }

    #[tokio::test]
    async fn probe_finds_listening_addresses() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let open = probe(vec![Ipv4Addr::new(127, 0, 0, 1)], port).await;
        assert_eq!(open, vec![Ipv4Addr::LOCALHOST]);
        drop(listener);
        assert!(probe(vec![Ipv4Addr::new(127, 0, 0, 1)], port).await.is_empty());
    }
}
