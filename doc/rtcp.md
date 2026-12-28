<!-- source: doc/zh_CN/rtcp.md blob: 928323e9e772feda63b40638c4fde0beaf7d8507 -->
# rtcp: TLS based on DIDs

rtcp is the tunnel protocol between devices implemented by cyfs-gateway; almost all connections between devices in BuckyOS go through it. What it does is close to TLS: it authenticates the peer, negotiates keys and encrypts the transport. The difference is that identity does not come from a domain certificate issued by a CA, but from DIDs (decentralized identifiers) and device documents signed by the owner, and that it lets devices behind NAT be reached. This article covers the problems rtcp solves, its connection model, the essentials of its handshake and authentication, a comparison with TLS, and where BuckyOS uses it. It is written for contributors and third-party developers who want to understand the network security model of BuckyOS. For the full protocol specification, see [RTCP v4 protocol and implementation](https://github.com/buckyos/cyfs-gateway/blob/main/doc/rtcp/rtcp.md) in the cyfs-gateway repository; this article only covers the essentials.

rtcp stands for Reverse TCP and has nothing to do with the Real-time Transport Control Protocol of the RFCs.

## The problems to solve

A BuckyOS Zone (the set of devices of one user or one household) usually consists of a few devices on a home network, plus an SN (Super Node, a node on the Internet that helps with access) on the Internet. Devices need to call each other's services, and browsers on the Internet need to access the Zone's pages. This raises three problems:

- Identity. Devices in a Zone have no certificates issued by a CA, and should not depend on CAs: a device's identity is its DID, and what can be trusted is the device document signed by the Zone's owner. An authentication method is needed that uses the public key in the device document directly to prove that "the peer is this device".
- Reachability. Devices are behind NAT, and nothing outside can connect in. A device that can only make outbound connections must still be able to "be accessed".
- Security through a relay. When there is no direct path, traffic has to go through an SN relay, but the relay should not see plain text, nor be able to impersonate either end.

rtcp's answer: two devices first establish a long-lived connection mutually authenticated by DID (a tunnel), then each stream gets its own encrypted connection; when access from outside is needed, the end that has already connected out "connects back" at the other side's request; a relay only forwards one underlying connection, and the outer rtcp handshake and encryption are done between the two ends.

## Connection model

rtcp has two kinds of connection:

- tunnel: a long-lived control connection that carries the handshake, heartbeats (`Ping`/`Pong`) and requests to open streams (`Open`/`ROpen`). A pair of devices keeps only one tunnel over a given path (direct, or through the same relay), reused according to the two sides' device public keys and the path.
- stream leg: each stream (a TCP stream or datagrams) gets a new TCP connection whose first packet is a `HelloStream` carrying the stream ID; after that, it is encrypted with a key derived for this stream alone.

The key point is that stream connections are always established by the side that initiated the tunnel:

```mermaid
sequenceDiagram
    participant A as Device A (behind NAT, initiates the tunnel)
    participant B as Device B (accepts connections, such as SN)
    A->>B: TCP connection + handshake, tunnel established
    Note over A,B: The tunnel stays online
    B->>A: ROpen (over the tunnel): please open stream X, target port 80
    A->>B: New TCP connection, first packet HelloStream(X)
    Note over A,B: Stream X is encrypted, A hands it to a local service by its rules
    A->>B: Open (over the tunnel): I want to open stream Y
    A->>B: New TCP connection, first packet HelloStream(Y)
```

When B wants to reach A, it sends `ROpen` and A connects back; this is the "Reverse TCP": A can be reached even behind NAT, as long as it has connected to B beforehand and keeps the tunnel. When A wants to reach B, it sends `Open` and then connects over itself. If the direction is wrong (the passive side receives `ROpen`), an explicit error is returned.

A successfully established tunnel only means that both sides have authenticated each other and confirmed the keys; each stream still goes through its own checks of direction, quota, authorization and target connection.

### URL form

In the tunnel framework of cyfs-gateway, rtcp connections are written as URLs (for the framework itself, see [Kernel: cyfs-gateway](kernel-gateway.md)):

```text
rtcp://<device DID or hostname>[:port]/<target>
rtcp://<percent-encoded bootstrap URL>@<device DID or hostname>[:port]/<target>
```

When the port is omitted, the `rtcp_port` in the peer's device document is used, or 2980 if there is none. The second form first establishes an underlying connection with the bootstrap URL (for example relayed through SN to the target device), then does the rtcp handshake with the target device on top of it. The relay only sees the plain-text handshake metadata and the ciphertext after it. Later streams use the same bootstrap method and never fall back to a direct connection.

## Identity: who the peer is

For each peer, rtcp records three things at once:

- the logical DID: the name the caller wants to connect to, or the name the peer declares in the handshake, such as a device name within the Zone;
- the canonical device DID: the `did:dev` derived from the Ed25519 public key the peer actually uses; tunnel reuse and proof of key possession both rely on it;
- the trust source: where this "name to public key" mapping came from.

There are several trust sources: addressing directly by `did:dev` (the public key is in the DID); trusted records of the local machine or of the Zone; the authoritative source of the DID method; and DNS TXT boot records, which are off by default. Business rules can decide permissions by trust source; for example, a peer that connects with only a public key (`did:dev`) does not inherit the owner or Zone permissions of a named device.

### Getting the peer's public key when connecting out

`authority_current` is required by default: first check the trusted records of the local machine and of the Zone (in BuckyOS, the Zone's records are served by system-config through local port 3180); if they give an answer, it is final, including negative answers such as "does not exist" or "revoked"; if they give no answer, query the authoritative source of that DID method, and the result must carry authoritative evidence. Ordinary DNS TXT records always rank after the authoritative source of the DID method; only when `dns_txt_bootstrap` is explicitly enabled and the authoritative source is truly unreachable are the `DEV=`/`PKX=` hints in TXT used, and they are marked as non-authoritative.

### Admission when accepting a connection

The peer includes its device document signed by the owner in the handshake. The receiver first verifies the peer's signature with the public key in the document, then verifies the document with the name resolution library. This step only uses caches already verified locally and the Zone's records; it does not query the authoritative source of the DID method for a single incoming handshake, so that nobody can use a handshake to make the node send queries out. Once verification passes, the configured relationship level decides whether to accept:

| `named_min_relation` | Requirement |
| --- | --- |
| `same_zone` | The document's owner is the same as this machine's, and the Zone in the document is also the same as this machine's |
| `known_owner` | The document verifies, and carries trusted evidence of an owner document |
| `any` | The document verifies; any relationship |

Peers whose document is explicitly negated (for example superseded by a newer version, or revoked) are rejected outright. Peers without a device document, and peers whose document this machine cannot verify for now (for example when it has no record at all, such as a device from another Zone connecting for the first time), are treated as anonymous and rejected by default (`anonymous: reject`); when this is explicitly allowed, they are accepted only on the public key they prove they hold, without owner or Zone information.

After a peer is accepted, if confirmation with the authoritative source in the background finds that its device document has been superseded by a newer version or negated, the existing tunnels of this identity are closed and its later connections are refused. One canonical device DID can correspond to only one verified logical name at a time, so that one key cannot pose as two device names.

## Handshake and encryption

A tunnel handshake exchanges four packets after the TCP connection is established:

1. `Hello` (plain text): the initiator's DID, its listening port, an optional device document JWT, and an EdDSA-signed token. The token's `aud` is `buckyos-rtcp-v4-hello`, and its content includes both sides' names, the peer's canonical device DID, an ephemeral X25519 public key, the issue time (valid for at most 60 seconds) and a nonce.
2. `HelloAck` (plain text): a token signed by the responder with its own device key (`aud` is `buckyos-rtcp-v4-ack`), carrying its own ephemeral X25519 public key and bound to the `Hello` it answers.
3. `HelloAckConfirm` (the first encrypted record): the initiator echoes the responder's challenge encrypted with the negotiated key, proving that both sides obtained the same key.
4. `TunnelResult` (encrypted): after its admission checks, the responder returns whether it accepts. The initiator only considers the tunnel established when it receives "accept".

The essentials of key derivation:

- ECDH on the two sides' ephemeral X25519 public keys gives a shared secret, from which HKDF-SHA256 derives the key and IV of the control channel. The derivation inputs include both sides' logical DIDs, canonical device DIDs, the two ephemeral public keys and the two nonces, so a difference in any one of name, key, role or handshake instance gives a different key.
- Each stream derives its own key from the control channel key and the stream ID; streams do not use the control channel key directly.
- The record layer is AES-256-GCM, with at most 16 KiB of plain text per record, and the two directions use different nonce sequences.
- Each key has a usage limit: for the control channel, at most 2^24 records or 4 GiB per direction, and 24 hours; for a stream, at most 2^20 records or 1 GiB per direction, and 24 hours. When a tunnel expires or the stream IDs run out, both sides close the old tunnel and get new keys from a new handshake next time; there is no in-place rekeying.

Datagrams (UDP semantics) are framed by length inside an encrypted stream, at most 65507 bytes each; they are messages emulated on a stream, and do not keep UDP's semantics of loss and reordering.

### Choosing an IP

When the peer has several addresses, rtcp uses the candidate IPs given by the name resolution library (sorted by the RTT and failure history recorded locally) and tries them concurrently like Happy Eyeballs: the first starts immediately, another starts every 250 milliseconds after that, and the first to complete the handshake wins. Later streams prefer the address that succeeded last time, also racing concurrently.

### Keepalive

A tunnel sends `Ping` periodically, and is closed and removed when no matching `Pong` comes back; a tunnel configured to be kept open long term (`keep_tunnel`) is rebuilt after a number of consecutive failures. Tunnels initiated by this end that have had no stream for a long time are closed.

## Each stream is authorized separately

Tunnel authentication only answers "who the peer is"; it does not mean the peer may access any service. Before forwarding, each stream goes through the process chain rules (the rule language of cyfs-gateway) on the rtcp protocol stack, and the rules can see:

- `source_device_id`, `source_canonical_device_id`: the peer's logical DID and canonical device DID;
- `source_identity_trust`: the trust source;
- `source_zone_relation`: `same_zone`, `cross_zone` or `unknown`;
- `dest_host`, `dest_port`, `protocol`, `stream_purpose`: the target the peer wants to connect to, and the type of stream;
- the source IP and port of the underlying connection.

When a stream is handed to an HTTP service, the gateway passes the peer DID and trust source authenticated by the handshake to the HTTP service; request headers with the same names sent by the client cannot forge them.

## Comparison with TLS

| | TLS (Web PKI) | rtcp |
| --- | --- | --- |
| Identity | Domain name, certificate issued by a CA | DID, device document signed by the owner |
| Root of trust | The CA list built into the system | The owner public key, the Zone's trusted records, the DID method's authoritative source |
| Authentication direction | Usually only the server | Mutual; both sides sign with their device keys |
| Key exchange | ECDHE | Ephemeral X25519, derived with HKDF-SHA256 |
| Record encryption | AES-GCM, ChaCha20-Poly1305, etc., negotiable | Fixed AES-256-GCM, no algorithm negotiation |
| Connection direction | The client connects to the server | Once one end keeps a tunnel, the other end can ask it to connect back, so devices behind NAT can be reached |
| Multiplexing | One session per connection | One control tunnel; each stream gets a new connection and a derived key |
| Through a relay | Not covered | Supports establishing the underlying connection through a relay first; the relay only sees handshake metadata and ciphertext |
| Identity privacy | TLS 1.3 encrypts certificates | Not provided: `Hello`, `HelloAck` and device documents are all plain text |
| Revocation | CRL, OCSP | Existing tunnels are closed when a document has a newer version or is negated by the authority; no periodic revocation polling |

rtcp is not meant to replace HTTPS for external access. Browsers still access the Zone with standard TLS and certificates from public CAs; rtcp is used between devices, and to carry outside TLS traffic into devices behind NAT.

## Known limitations

The following are risks the current implementation explicitly accepts:

- `HelloStream` has no additional message authentication. An attacker on the link who knows the ID of a pending stream can take it over, but can only cause denial of service; they can neither read nor forge business data.
- There is no authenticated close record. A connection closed at a record boundary is treated as a normal end, so tail truncation cannot be distinguished from a normal close.
- No identity privacy is provided; an observer on the link can see both sides' DIDs and device documents.
- Handshake packets are limited to 64 KiB, so an oversized device document cannot fit in `Hello`.
- There is no periodic revocation polling in the background. If a device that has been revoked no longer connects to this node, its existing tunnels can only be cleaned up by heartbeats, expiry rotation or on-demand confirmation with the authority.

## Where BuckyOS uses rtcp

- The cyfs-gateway on every node has an rtcp protocol stack `node_rtcp`, whose port comes from the device document (default 2980) and whose identity is the local device DID. It rejects anonymous peers, and named peers need at least `known_owner`.
- Service calls within a Zone: the local NodeGateway (`127.0.0.1:3180`) forwards requests over rtcp to the node that provides the service. The direct candidate in the routing table is `rtcp://<node name>.<Zone hostname>/`; candidates relayed through SN or a ZoneGateway use the bootstrap form, and the rtcp to the target node is still end to end. So the service protocol can be plain HTTP.
- Tunnels kept open long term: nodes whose access mode is not a fixed public IP (`wan`) keep a tunnel to the SN relay when the Zone has an SN; OODs also keep tunnels to each other, and ordinary nodes keep tunnels to at most two OODs. SN uses this tunnel to bring outside access in with `ROpen`.
- Access from the Internet: once the node's gateway has reported to SN that it has its own certificate, SN does not decrypt HTTPS addressed to the Zone's domain; it sends the raw TLS traffic over rtcp to port 443 on the node, where the node terminates TLS; HTTP goes to port 80. For the situation before the report, see the "SN relay" section of [Kernel: cyfs-gateway](kernel-gateway.md). The `node_rtcp` rules state that peers outside the Zone (including SN) can only reach 80 and 443.
- The device identity services see: NodeGateway writes the peer device DID and trust source authenticated by rtcp into the `X-Cyfs-Rtcp-Device` and `X-Cyfs-Rtcp-Trust` request headers, after first removing any headers with the same names sent by the client.
- Cross-Zone access: system services reach port 80 of other Zones through the SOCKS5 exit at the local `127.0.0.1:3186`; the exit connects over rtcp to the entry device of the other Zone, and the other side decides whether to accept by its own admission rules. When the other gateway has not verified this device's document before, the admission rules above make it reject the device as an anonymous peer; the cross-Zone client then switches to HTTPS to reach the other Zone, and tries rtcp again every 300 seconds.
- Node Executor: when other nodes reach local port 3184 over rtcp, the rules look up `source_device_id` in the allowlist.
- Evidence of direct connectivity: node-daemon queries the local gateway for the state of rtcp tunnels and reports it as network observations, from which the scheduler judges whether two nodes can connect directly.

## Relay extensions (planned)

> **Planned:** The relay currently only has an explicit one-hop form: the caller writes in the URL which relay to go through first. The cyfs-gateway repository has a [design draft for an RTCP Overlay peer-to-peer tunnel network](https://github.com/buckyos/cyfs-gateway/blob/main/doc/rtcp/rtcp%20rely.md), which envisions letting any node act as a relay, supporting transparent forwarding and multi-hop paths, and turning SN from "the only relay" into one ordinary peer among others. None of this is implemented yet.

## Implementation

- `src/components/cyfs-gateway-lib/src/rtcp/rtcp.rs` in cyfs-gateway: identity resolution, handshake, tunnel management, `Open`/`ROpen`, IP racing
- `src/components/cyfs-gateway-lib/src/rtcp/package.rs` in cyfs-gateway: control packet format and parsing
- `src/components/cyfs-gateway-lib/src/rtcp/stream_helper.rs` in cyfs-gateway: waiting for and handing over `HelloStream`
- `src/components/cyfs-gateway-lib/src/rtcp/datagram.rs` in cyfs-gateway: datagram framing
- `src/components/cyfs-gateway-lib/src/aes_stream.rs` in cyfs-gateway: the AES-256-GCM record layer and key usage limits
- `src/components/cyfs-gateway-lib/src/stack/rtcp_stack.rs` in cyfs-gateway: configuration of the rtcp protocol stack, admission, and authorization of each stream
- `src/name-client/` in buckyos-base: IP resolution and sorting, device document verification
- `src/rootfs/etc/boot_gateway.yaml`: BuckyOS's `node_rtcp` protocol stack and rules, the `X-Cyfs-Rtcp-Device` request header
- `src/kernel/node_daemon/src/boot.rs`: the targets of long-lived tunnels, the list of names that skip resolution through Zone records
- `src/kernel/node_daemon/src/gateway_tunnel_probe.rs`: querying tunnel state
- `src/kernel/scheduler/src/zone_route_builder.rs`: generating the rtcp URLs for direct and relayed connections
- `src/kernel/node_daemon/src/sn_zone_info.rs`: which devices keep a tunnel to SN
- `src/kernel/buckyos-api/src/cross_zone_client.rs`: cross-Zone calls go over rtcp through the 3186 exit first, and switch to HTTPS when that fails

Related documents in the cyfs-gateway repository: [RTCP v4 protocol and implementation](https://github.com/buckyos/cyfs-gateway/blob/main/doc/rtcp/rtcp.md), [Quick deployment of an HTTPS + RTCP transition node](https://github.com/buckyos/cyfs-gateway/blob/main/doc/rtcp/rtcp_https_transition_quickstart.md).

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [SN (Super Node)](../design/arch/gateway/SN.md)
- [Multi-link selection for services](<../design/arch/gateway/服务的多链路选择.md>)
