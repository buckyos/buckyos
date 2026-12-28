<!-- source: doc/zh_CN/kernel-gateway.md blob: 00bc64ab81eefefa594df45b7292b49f69fcc374 -->
# Kernel: cyfs-gateway

Every BuckyOS node runs a cyfs-gateway process. Calls between services in a Zone, browser access to the Zone from the Internet, connections between devices across NAT, and requesting and renewing TLS certificates all go through it. This article covers the three roles cyfs-gateway plays in BuckyOS (NodeGateway, ZoneGateway, SN relay), its core mechanisms (the tunnel framework and the process chain configuration language), how a request is routed to a particular service instance on a particular node, and where its configuration comes from. It is written for contributors and third-party developers who want to understand the network structure of BuckyOS; after reading it, you should be able to read the gateway configuration files on a node, and know where to start looking when you want to know "why a request took this path".

cyfs-gateway is a separate repository (<https://github.com/buckyos/cyfs-gateway>). Below, references to its source are written as "`src/…` in cyfs-gateway"; paths without a repository name are in the BuckyOS repository.

## Why a kernel-level gateway

BuckyOS nodes are mostly on home networks: they have no fixed public IP, are often behind NAT, their LAN addresses change when the router restarts, and the devices of one Zone may be spread over several LANs. If every service handled these problems itself, every service would have to implement address discovery, NAT traversal, relaying, encryption and identity checks.

BuckyOS hands these problems to cyfs-gateway in one place:

- services only listen on local ports, most of them bound only to `127.0.0.1`, and are not directly exposed to the network;
- to reach a service on another node, the caller only talks to the local gateway, which decides whether to connect directly, through an rtcp tunnel, or through a relay;
- connections between devices use rtcp (an encrypted tunnel authenticated by device DIDs; see [rtcp: TLS based on DIDs](rtcp.md)), so the service protocol itself can be plain HTTP while the transport is still encrypted and the service knows which device is on the other end;
- TLS termination, routing by subdomain and certificate requests for the external entry point are all done on the gateway.

The gateway's forwarding rules are not hard-coded; they are driven by data files that the scheduler generates. If the scheduler has a problem, the gateway keeps working with the last configuration written to disk.

## Three roles

The same cyfs-gateway program plays different roles depending on its configuration.

### NodeGateway: the single entry point on each node

The cyfs-gateway on every node is that node's NodeGateway. It serves HTTP on port 3180; local system services and apps reach services on any node in the Zone through `http://127.0.0.1:3180/kapi/<service name>`, and apps in containers use the host's address on the container network plus port 3180. kRPC services (kRPC is the RPC protocol between system services) are usually mounted under `/kapi/<service name>`.

The rules the runtime library uses to choose a service address (`get_kernel_service_url` and `get_zone_service_url` in `src/kernel/buckyos-api/src/runtime.rs`):

- Services and app backends running on a node: when the target service has a running instance on this node, they access its actual port directly; otherwise they use port 3180 of the local NodeGateway. Even when the target is on the same LAN and could be reached directly, traffic goes through the gateway over rtcp, because plain-text traffic on a LAN is not safe either.
- Clients running outside the Zone: they access `https://<Zone hostname>/kapi/<service name>`, that is, they come in through the ZoneGateway.

Port 3180 is actually bound on all addresses (`[::]:3180`), because processes in containers also need to reach it. So the security of 3180 cannot rely on the bind address; it is provided jointly by the host firewall, the gateway's routing rules and the services' own authentication.

The `node_gateway` HTTP service (supporting both HTTP/1.1 and HTTP/2, with a 900-second upstream response timeout) dispatches requests by the following rules, written in `src/rootfs/etc/boot_gateway.yaml`:

| Request | Handled by |
| --- | --- |
| Path `/kapi/<service name>` | That service |
| `/.well-known/*`, `/1.0/identifiers/*` | system-config (which serves the Zone's own DID Documents) |
| `/sso_callback`, `/sso_refresh`, `/sso_logout`, `/sso/oauth/*`, etc. | control-panel (the login flow) |
| `/ndm/*`, `/ndn/*`, `/nfs/v1/*`, `/bucket/*`, `/s3/*`, `/kapi/dfs/*` | nfs-server |
| `/home/*` | homestation |
| `/kapi/kevent/*` | The local kevent service (port 3181) |
| Host name `public.<Zone hostname>` | The local public directory |
| Host name `<app>.<Zone hostname>` or `<app>-<Zone hostname>`, or the Zone hostname itself | The corresponding app or system page |

`/kapi/kevent/*` is forwarded to the local kevent before any other check, and kevent's HTTP entry point does not require a session token (see [Kernel flow: kevent and kmsg](flow-kevent-kmsg.md)). For app pages, the gateway first does a login check: public apps are let through directly; other apps require the `buckyos_session_token` in the cookie to be issued by verify-hub, to be a user session, and to target exactly this app instance; otherwise the request is redirected to `https://sys.<Zone hostname>/login`. Before forwarding, the gateway removes headers such as `X-Cyfs-Rtcp-Device` and `X-Cyfs-Rtcp-Trust` sent by the client, and fills them in again from the result of the rtcp handshake, so services can trust the device identity in these headers; it also writes `X-Forwarded-Proto` and `X-Forwarded-Host`. Permission checks on service paths are done inside the services; see [Permissions and privacy](permission-and-privacy.md).

NodeGateway also provides a few local entry points:

| Port | Purpose |
| --- | --- |
| 2980 (TCP) | The rtcp protocol stack `node_rtcp`; tunnels between devices all connect here. The port can be changed in the device document |
| 3185 | SOCKS5 entry point through which local processes and containers reach Node Executor on other nodes (the entry point on a node that runs Agent commands, port 3184); only accepts connections from `127.*` and `172.*` |
| 3186 (listens only on `127.0.0.1`) | SOCKS5 exit through which local system services reach other Zones; it can only connect to port 80 of the other Zone, reached over rtcp |

### ZoneGateway: the Zone's external entry point

ZoneGateway is the Zone's external access point, responsible for Internet access, TLS termination and routing by subdomain. It is usually the OOD, but it can also be a node that only serves as the entry point, for example a cheap cloud server with a public IP (marked with the `#` prefix in the OOD list; see [Kernel flow: boot](flow-boot.md)).

ZoneGateway and NodeGateway are the same program. The configuration related to the entry point has two parts:

- `zone_gateway_http`: receives HTTP on port 80 and hands it to the same `node_gateway` service. It is in the static configuration of every node.
- `zone_tls`: terminates TLS on port 443, with a certificate covering `<Zone hostname>` and `*.<Zone hostname>` and ALPN offering `h2` and `http/1.1`; after decryption it also hands traffic to `node_gateway`. The scheduler writes this part into each node's `gateway_config`; it is generated only when the Zone uses SN or has a domain hosting method configured.

In other words, every node is able to be the ZoneGateway; the routing rules are exactly the same as NodeGateway's, with one more TLS protocol stack. Which node actually acts as the ZoneGateway depends on where outside traffic is sent: the device the Zone's domain resolves to, or the target SN forwards to. The default ZoneGateway in the Zone document is the first device in the OOD list that can act as an entry point; the scheduler also uses it when it generates relay paths. The paths a browser takes to reach the Zone:

```text
Browser --HTTPS--> ZoneGateway (TLS termination) --> node_gateway --local or rtcp--> service
Browser --HTTPS--> SN (forwards by domain, no decryption) --rtcp--> ZoneGateway (TLS termination) --> ...
```

The second path is the situation after the gateway has reported its own certificate to SN; for the situation before that, see "SN relay" below.

Subdomains are assigned by the scheduler: `sys.<Zone hostname>` points to control-panel, and by default so do the Zone hostname itself, `www` and `homestation`; `share` and `s3` point to nfs-server (share links and the S3-compatible entry point for buckets); `aiws-<workspace id>.<Zone hostname>` points to the AiWorkspace service; apps are exposed under the subdomains they declare.

Certificates are requested and renewed automatically by the gateway (ACME, DNS-01 challenge). The scheduler generates the `acme` configuration according to the Zone's domain hosting method: the default domain through SN and your own domains managed by SN use `sn-dns`, which writes the challenge to SN; DNS API hosting uses `dns-api`, which writes the challenge to the DNS provider; uploaded certificates get no `acme`, and the system does not renew them (see [Custom certificates](../sdk/enterprise/custom-cert.md)). When the Zone uses SN, `self_cert_report` is also generated: once the gateway's TLS stack has loaded valid certificates for both `<Zone hostname>` and `*.<Zone hostname>`, it reports to SN that "these domains are served with my own certificate", and SN changes how it forwards accordingly (see the next section).

### SN relay: when there is no public entry point

SN (Super Node) is a helper node on the Internet; the SN service is also implemented in the cyfs-gateway repository. When a node's access mode is not `wan` (fixed public IP), NodeGateway keeps a long-lived rtcp connection (keep tunnel) to the relay that SN assigns. When an outside request reaches SN, SN looks up the target device by domain and opens a reverse connection over this tunnel into the node:

- HTTPS, after the gateway has reported its own certificate: SN only looks at the domain in the TLS handshake and forwards the raw TLS traffic over rtcp to port 443 on the node, where the node terminates TLS. SN does not hold the private key of the Zone's certificate and cannot see HTTPS content.
- HTTPS, before the gateway has reported: for the default domain `<username>.web3.<SN domain>` itself, SN terminates TLS with its own wildcard certificate, then forwards as HTTP over rtcp to port 80 on the node; during this period SN can see the request content. Subdomains of the default domain and your own domains cannot be reached over HTTPS through SN at this point.
- HTTP: forwarded to port 80 on the node. This port is handled directly by `node_gateway` inside the rtcp stack, so it can see the visitor's rtcp identity.
- rtcp: other devices can establish rtcp tunnels with the node through the SN relay; the outer tunnel is still encrypted end to end with the target device's identity.

The `node_rtcp` rules limit what peers from outside this Zone (including SN) can reach: only 80 and 443; all other ports are refused. Devices in the same Zone are not subject to this limit; this node connects on their behalf to the target address and port they request. Port 3184 of Node Executor has a separate device allowlist.

The trust boundary of SN lies in the domain: after the gateway reports its own certificate, SN cannot decrypt traffic, but it controls the resolution of the default domain and could in theory request a certificate for that domain. Users who do not want to rely on this should use their own domain, or give the Zone a ZoneGateway reachable from the Internet.

## Core mechanisms

### The tunnel framework: links expressed as URLs

cyfs-gateway unifies all the ways of establishing a connection as tunnels, described by URLs of the form `<scheme>://[<params>@]<remote>/<target>`: `remote` is the peer reached first, and `target` is what to access once there. For example:

| URL | Meaning |
| --- | --- |
| `tcp:///127.0.0.1:3200` | No remote; connect directly to `127.0.0.1:3200` over local TCP |
| `rtcp://ood2.example.zone/:3200` | First establish an rtcp tunnel to device `ood2`, then have the peer access its own local port 3200 |
| `rtcp://<bootstrap>@ood2.example.zone/:3200` | First establish the underlying connection with the percent-encoded `<bootstrap>` URL (for example through SN), then establish an rtcp tunnel to `ood2` on top of it |
| `socks://user:pass@127.0.0.1:1080/...` | Through a SOCKS5 proxy |

The built-in schemes are `tcp`, `udp`, `tls`, `quic`, `socks`, `ptcp`, plus `rtcp` and `rudp`. They have different capabilities: for example, `tls` and `quic` only support streams, and `udp` only supports datagrams. What sets `rtcp` apart from the others is that it has device-level multiplexing (a pair of devices shares one tunnel), its own listening stack, and support for keeping tunnels open long term (keep tunnel); it is closer to "a long-lived link between devices" than to a one-off outbound connection. The upper-layer forwarding commands, HTTP upstreams and SOCKS services all establish connections by URL through the same `TunnelManager`; adding a protocol only requires implementing the tunnel interface and registering a scheme.

> **Planned (partly implemented):** The nested form "borrow an underlying connection first, then establish the outer tunnel on top of it" is currently implemented only by rtcp; as a general way to compose all protocols, it is still planned.

### Configuration model: stack, server and process chain

cyfs-gateway's configuration consists of a few kinds of objects:

- stack: a listening port and protocol, such as `tcp`, `tls`, `udp`, `quic`, `rtcp`. Incoming connections are handled by the rules on its hook points.
- server: a service that handles requests, such as `http` (BuckyOS's `node_gateway`), `dir` (static directory), `socks`, `dns`.
- collection: a data table used in rules, which can be loaded from a JSON file. BuckyOS loads the parts of `node_gateway_info.json` as tables such as `APP_INFO`, `SERVICE_INFO`, `ROUTES`, `NODE_ROUTE_MAP`, `TRUST_KEY` and `NODE_INFO`.
- process chain: rule scripts written on hook points.

process chain is a rule language embedded in the gateway, not a general-purpose scripting language. The host (a stack or a server) decides when it runs, which variables are injected (such as `REQ.host`, `REQ.path`, `REQ.dest_port`, `REQ.source_device_id`) and which commands may be called; the script reads and writes these variables, makes decisions and transformations, and finally gives a structured result that the host executes. A chain is made of several blocks with priorities; blocks share the chain's variables and can call another block with `exec`. Common results are:

- `server <name>`: hand over to a server;
- `forward <URL>`, or `forward round_robin --map ... --backup-map ...` with candidate groups: forward through the tunnel framework;
- `call-server`, `redirect`, `reject`, `error`: call a service, redirect, refuse, return an error.

For example, the protocol stack on port 3180 has a single rule, `return "server node_gateway";`, which hands all connections to `node_gateway`; the rules of `node_gateway` then find the app or service by host name and path, and finally forward. For the complete list of commands, see the [command reference](https://github.com/buckyos/cyfs-gateway/blob/main/doc/reference.md) of cyfs-gateway.

## Service selection: how a request finds an instance

A service on a node calls `http://127.0.0.1:3180/kapi/verify-hub`. How does the request reach verify-hub on a particular node? Selection happens in three layers, each handled by a different component.

Layer one: choosing the provider node. The scheduler generates service info from the reports of service instances: only instances whose state is running and that have a proof of liveness within the last 90 seconds count as available, and the info of a given service is refreshed at intervals of at least 30 seconds. What goes into the gateway configuration is `service_info.<service name>.selector`: the port and weight of each provider node.

Layer two: choosing the path to a node. The scheduler generates a separate routing table `routes` for each node, and the same target node can appear differently in the tables of different source nodes: nodes on the same LAN prefer a direct connection, while a node elsewhere may only be reachable through a relay. There are at most three candidates for each target node:

| Candidate | Priority | When present |
| --- | --- | --- |
| `direct`: `rtcp://<target>.<Zone hostname>/` | 10 | There is evidence of direct connectivity: the target has an owner-signed public IP, the latest probe reached it, both sides have global IPv6, the target's access mode is reachable from the Internet (`wan`, `wan_dyn`, `portmap`), both sides are on the same `net_id`, or they can be inferred through a common OOD to be on the same LAN |
| `via-sn`: relayed through SN | 30 | The Zone has an SN, and neither the source node nor the target is `wan` |
| `via-zone-gateway-<name>`: relayed through a ZoneGateway | 40 | The OOD list has an entry node that can act as a relay (the first entry that can be an entry point and has an IP or an access mode reachable from the Internet), and it is neither the source node nor the target |

The URL of a relay candidate is `rtcp://<percent-encoded relay URL>@<target>.<Zone hostname>/` (for the form, see "The tunnel framework" above). When there are already candidates ahead of it, a relay candidate added later is marked as a backup (`backup`): when there is a direct candidate, both kinds of relay are backups; when there is none, the one through the ZoneGateway is the backup. The gateway's rules put the primary candidates of all provider nodes in one group and the backup candidates in another, then run:

```text
forward round_robin --map $primary_peers --backup-map $backup_peers \
        --group "service:${SERVICE_ID}" --next-upstream "error,timeout" --tries 3;
```

This means: round-robin by weight among the primary candidates; the next candidate is tried only when establishing the connection fails or times out, and the backups are used only when no primary candidate is available; one request tries at most 3 candidates; failure records are grouped per service and do not affect each other. Switching only happens while the connection is being established; once the request has been sent, there is no transparent migration. When the target node is this node, the request is forwarded directly to `127.0.0.1:<port>`.

Layer three: choosing the IP. An rtcp candidate only names the device; which IP to use is decided by rtcp and the name resolution library: they first resolve the candidate IPs (when the device document lists fixed IPs, only those are used; otherwise the name resolution result is used, and when the target is a confirmed device of the same Zone, the addresses that device reported in system-config are merged in), sort them by the RTT history and failure counts recorded locally, then try them concurrently in the style of Happy Eyeballs: the first starts immediately, another starts every 250 milliseconds after that, and the first to complete the rtcp handshake wins. So that the gateway can look up the addresses devices report, node-daemon registers local port 3180 as a name resolution source of the gateway once boot is complete, and the queries reach system-config through 3180. On nodes that do not run system-config, this query itself has to go over rtcp to reach the OOD; to avoid the loop "resolving needs a connection, connecting needs resolving", node-daemon writes the targets and relays of the routing table into `name_client.zone_locker_bypass` in the gateway configuration, so that this source is skipped when resolving them.

An important constraint of this layering is that the gateway only chooses among explicitly given candidates, and never "invents" a relay path itself. So when troubleshooting, first check whether the routing table has the expected candidates: if the table has no direct candidate, the request not going direct is correct; if the table has one but it was not used, then look into the gateway and the tunnel.

> **Planned (partly implemented):** The scheduler already generates `did_ip_hints` for each target (the IPs usable for a direct connection and where they come from) and writes them in `node_gateway_info.json`, but the gateway does not read them yet; IP candidates still come from name resolution as described above. A standard selector that chooses providers by policies such as RTT, cost and failover is also still planned; currently the scheduler only generates two kinds of service info: a single instance, and several instances with weights.

## Where the configuration comes from

### File structure

When the gateway process starts, it reads `$BUCKYOS_ROOT/etc/cyfs_gateway.yaml`, which includes the following files in order:

| File | Source | Content |
| --- | --- | --- |
| `node_gateway_params.json` | Written by node-daemon from the local device document | The local device DID and rtcp port, used as template parameters |
| `user_gateway.yaml` | The user | Custom configuration; overridden where it conflicts with the generated configuration that follows |
| `boot_gateway.yaml` | Installed with the system (source file `src/rootfs/etc/boot_gateway.yaml`) | The static part: the protocol stacks, the `node_gateway` service with all its routing rules, and the definitions of the data tables; it in turn includes `cross_zone_socks_params.json` generated by node-daemon (the credentials of the cross-Zone exit) |
| `node_gateway.json` | Written by node-daemon, content from the scheduler | The dynamic part: the ZoneGateway's TLS stack, ACME, certificate reporting, directory services for static web apps, tunnels to keep open, the name resolution bypass list |
| `post_gateway.yaml` | The user | Custom configuration that overrides everything before it |

The merge rules are: later files override scalars with the same name in earlier ones, objects are merged level by level, and arrays are appended (identical elements are not duplicated). The data tables that the rules read are kept separately in `node_gateway_info.json` (routing and service tables) and `node_executor_acl.json` (the Node Executor allowlist).

### Generated by the scheduler, applied by node-daemon

The scheduler generates two configurations for each node and writes them into system-config (`src/kernel/scheduler/src/system_config_agent.rs`, `zone_route_builder.rs`):

- `nodes/<node name>/gateway_info`: `node_info` (this node's name, the Zone hostname, the relay used for cross-Zone access), `app_info` (subdomains to apps or services), `service_info` (services to provider nodes), `routes` (path candidates to other nodes), `node_route_map` (one rtcp URL per node, the fallback when `routes` has no entry for a node), `trust_key` (the public keys that verify login tokens) and `did_ip_hints`.
- `nodes/<node name>/gateway_config`: `zone_tls`, `acme` and `self_cert_report`, generated according to the Zone's domain hosting method, plus the directory services for static web apps.

node-daemon pulls these two configurations in its main loop (about every 5 seconds): when `gateway_info` changes, it writes it to `etc/node_gateway_info.json`; `gateway_config` is merged with the tunnel targets to keep open and the name resolution bypass list and written to `etc/node_gateway.json`, and when it changes the gateway is told to reload; when the set of tunnels to keep open changes, the gateway is restarted. When system-config cannot be read, the gateway keeps using the existing files.

During boot the scheduler is not running yet, so node-daemon first writes a minimal `node_gateway_info.json` itself: system-config points to all OODs, with a direct candidate and a candidate through SN for each OOD. Once the scheduler is up, it overwrites this file. Both configurations write the same file and are read by the same rules; the gateway does not distinguish a "boot mode" from a "normal mode". For details, see [Kernel flow: boot](flow-boot.md).

The local gateway also has a control interface at `http://127.0.0.1:13451`, which only accepts tokens signed with the gateway's local private key. node-daemon uses it to query tunnel state (the result is written into the local device information as network observations, from which the scheduler judges evidence of direct connectivity) and to register name resolution sources.

## Implementation

- `src/rootfs/etc/boot_gateway.yaml`: the static gateway configuration and all routing rules
- `src/rootfs/etc/cyfs_gateway.yaml`, `user_gateway.yaml`, `post_gateway.yaml`, `node_gateway.json`, `node_gateway_params.json`: the configuration entry point and the initial content of each layer's file
- `src/kernel/scheduler/src/system_config_agent.rs`: generating `gateway_info` and `gateway_config`, service selectors, ACME and TLS stack configuration
- `src/kernel/scheduler/src/zone_route_builder.rs`: generating path candidates and `did_ip_hints` per source node
- `src/kernel/scheduler/src/scheduler.rs`: liveness of service instances and the refresh interval of service info
- `src/kernel/node_daemon/src/node_daemon.rs`: pulling and applying the gateway configuration, reloading and restarting the gateway
- `src/kernel/node_daemon/src/boot.rs`: the boot-time routing table, long-lived tunnel targets, the name resolution bypass list, the credentials of the cross-Zone exit
- `src/kernel/node_daemon/src/gateway_name_provider.rs`: registering 3180 as a name resolution source of the gateway
- `src/kernel/node_daemon/src/gateway_tunnel_probe.rs`: querying tunnel state through the control interface
- `src/kernel/node_daemon/src/sn_zone_info.rs`: choosing the SN relay
- `src/kernel/buckyos-api/src/runtime.rs`: choosing service addresses, `DEFAULT_NODE_GATEWAY_PORT`
- `src/components/cyfs-gateway-lib/src/tunnel.rs` and `tunnel_mgr.rs` in cyfs-gateway: the tunnel framework
- `src/components/cyfs-gateway-lib/src/stack/` and `src/components/cyfs-gateway-lib/src/server/` in cyfs-gateway: the protocol stacks and servers
- `src/components/cyfs-process-chain/` in cyfs-gateway: the process chain language
- `src/components/cyfs-gateway-app-lib/src/config_merger.rs` in cyfs-gateway: including and merging configuration files
- `src/components/cyfs-sn/` in cyfs-gateway: the SN service
- `src/web3-gateway/web3_gateway.yaml` in cyfs-gateway: the gateway configuration on the SN side, forwarding by TLS domain and the two ways of handling HTTPS before and after a Zone reports its own certificate

Related documents in the cyfs-gateway repository: [tunnel framework](https://github.com/buckyos/cyfs-gateway/blob/main/doc/tunnel%E6%A1%86%E6%9E%B6.md), [process chain core model](https://github.com/buckyos/cyfs-gateway/blob/main/doc/process_chain_core_model.md), [command reference](https://github.com/buckyos/cyfs-gateway/blob/main/doc/reference.md).

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [Network and access](../design/arch/06_network_and_gateways.md)
- [Gateway architecture issues](../design/arch/gateway/readme.md)
- [Clustering a Zone](<../design/arch/gateway/Zone集群化.md>)
- [Multi-link selection for services](<../design/arch/gateway/服务的多链路选择.md>)
- [BuckyOS Service Selector](<../design/arch/gateway/service selector.md>)
- [How the Boot Gateway configuration is generated](<../design/arch/gateway/boot_gateway的配置生成.md>)
- [Test points for building zone routes](<../design/arch/gateway/test zone_route_build.md>)
- [SN (Super Node)](../design/arch/gateway/SN.md)
- [Zone Boot Config and ZoneGateway](<../design/arch/gateway/zone-boot-config与zone-gateway.md>)
