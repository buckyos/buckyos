<!-- source: doc/zh_CN/flow-boot.md blob: 62e39a76d72b828760b7171ba2f8ea660f737567 -->
# Kernel flow: boot

When a single-machine operating system starts, everything it needs is on its local disk. A system made of several devices is different: when a node starts, it only knows about itself. To join a Zone, it also needs to know who owns the Zone, which core nodes it has and where they are now, and it must be able to confirm that this information has not been tampered with. This article covers the whole path of a BuckyOS node from power-on to connecting to its Zone: what activation sets up, where each boot gets the missing information and how it verifies it, how core nodes find each other, and how ordinary nodes join. It is written for contributors and third-party developers who want to understand the BuckyOS kernel; after reading it, you should be able to say which file and which external service each step of node boot depends on, and where boot gets stuck when something goes wrong.

## Why booting needs outside information

First, a few terms. A Zone is a set of devices owned by one user, and the basic scope that BuckyOS manages and schedules. The devices in a Zone are called nodes; the nodes that host core services such as system-config (the Zone's KV source of truth) and the scheduler are called OODs (Owner Online Devices). Today a Zone has 1 OOD; a high-availability Zone made of 2n+1 OODs is planned (see "How OODs find each other" below). SN (Super Node) is a helper node on the Internet that provides name resolution, certificate challenges and relaying for Zones. A DID is a decentralized identifier; the document obtained by resolving a DID is called a DID Document, and it contains public keys and the information needed for boot.

BuckyOS mainly runs on home and small-team networks. The boot design rests on these assumptions:

- devices are usually behind NAT, their IP addresses change, and they may have no public entry point;
- DNS may be poisoned, so any information obtained from the network must be independently verifiable;
- devices usually have no keyboard or display, and users can only manage them remotely. If one wrong configuration makes the system unreachable for good, the user may have to bring the device back and reinstall it.

This gives the division of labor in boot: **activation establishes trust, boot restores trust, and runtime evolves state.** During activation, the owner (the person who owns the Zone) brings the device into their Zone, and the root of trust (the owner's public key) is written to the device at that point. After that, each boot only uses this local root of trust to verify information obtained from the network, and never replaces the root of trust during boot. Changes to the Zone's topology are either made at runtime, or accepted at the next boot on the condition that the transition is smooth.

## What a node knows when it starts

The table below lists the information boot needs, where it comes from, and how it is confirmed to be trustworthy. The paths `etc/`, `security/` and `local/` are relative to the runtime directory `$BUCKYOS_ROOT` (default `/opt/buckyos/`).

| Information needed | Source | How it is confirmed |
| --- | --- | --- |
| Which Zone I belong to, who the owner is, the owner's public key | `etc/node_identity.json` (written during activation) | It is the root of trust itself, confirmed by the owner during activation |
| This device's private key and device document | `security/<device hostname>/`, `local/identity/<device hostname>/` | The device document is signed by the owner |
| Zone document: OOD list, SN, entry nodes | The last accepted state (Last Known Good State), `resolve_did` resolution, DNS TXT records | Only JWTs signed by the owner are accepted, verified with the owner public key stored locally |
| Which SN to use for relaying | `etc/sn_zone_info.json`; if absent, `sn` in the Zone document | Comes from the SN account's response during activation; SN only forwards encrypted traffic |
| The current addresses of other OODs | LAN UDP discovery, `finder_cache.json`, DNS, SN | Discovery responses carry a device document signed by the owner |
| Everything else: users, services, permissions | system-config | Provided by system-config after boot |

"Device hostname" is the hostname form of the device DID, for example `ood1.test.buckyos.io`. This table is also a map for troubleshooting boot: if the first two rows are missing, the node enters activation mode; if the third row cannot be obtained, the first boot fails; if the fourth and fifth rows cannot be obtained, nodes cannot connect to each other, but a single-OOD Zone can still boot locally.

## Activation: establishing trust for the first time

### The activation service

A newly installed node is started by the system service as `node_daemon --enable_active` (on Linux, the systemd unit `buckyos.service`). node-daemon is the process on each node that brings the node to its target state. When it starts, it first reads `etc/node_identity.json`; if the file cannot be read or is malformed, the device has not been activated yet, so it starts the activation service on port 3182:

- `POST /kapi/active`: the kRPC interface used for activation;
- `GET /device`: returns brief information about the device (hostname, architecture, operating system, CPU, memory, disks and activation state), used to show which device this is before activation;
- `/`: the activation page (source in `src/kernel/node_active/`). Its static files are installed in `bin/node-active/`, and `active_config.json` in the same directory configures the SN to use (`sn_base_host`, `http_schema`, and optionally `acme_issuer`).

> **Planned:** Finding devices that are waiting for activation automatically by UDP broadcast on the LAN, and protecting the `/device` interface with the key on the device label, are not implemented yet. Today you open `http://<device IP>:3182/` with the device's IP address.

For how to open the activation page and what to fill in at each step, see the "Activation" section of the [Enterprise deployment guide](../sdk/enterprise/deploy.md). Below we only cover how the choices on the activation page affect boot.

### Access mode and domain

The first step on the activation page is choosing the access mode. It decides how outside traffic gets into the Zone, and corresponds to `net_id` in the device document:

| `net_id` | Option on the activation page | Reachability of the entry node | Traffic relayed through SN |
| --- | --- | --- | --- |
| `nat` | SN relay | No public entry point | All |
| `portmap` | Direct connection, only the RTCP port mapped | The rtcp port (default 2980) can be mapped, 443 cannot | HTTP(S); rtcp goes direct |
| `wan_dyn` | Direct connection, full port mapping | 443 and 2980 reachable from the Internet, IP changes | None normally; a backup tunnel to SN is kept |
| `wan` | Fixed public IP | 443 and 2980 reachable from the Internet, IP fixed | None, and no connection to SN |

rtcp is the encrypted tunnel protocol that BuckyOS authenticates with device DIDs; see [rtcp: TLS based on DIDs](rtcp.md).

There are two kinds of domain:

- The default domain `<username>.web3.<SN domain>`. The Zone's DID is the owner's DID on BNS (the decentralized name system of BuckyOS), of the form `did:bns:<username>`. Both the addresses and the boot records are answered by SN, and the certificate is issued automatically by the node through a DNS-01 challenge via SN.
- Your own domain; the Zone's DID is `did:web:<domain>`. DNS can be managed by SN, managed manually, or handled by the node, which writes the records with a token from your DNS provider; the certificate can be issued automatically or uploaded. All three methods need a `_pkx.<domain>` TXT record to prove that the domain belongs to this owner. Before activation, the node checks the records directly against the authoritative DNS, and activation is only allowed when all checks pass; they are checked once more at commit. For how to get a token from each provider, see [DNS provider setup](../sdk/enterprise/dns-providers/README.md); for the requirements on uploaded certificates, see [Custom certificates](../sdk/enterprise/custom-cert.md).

The domain hosting information for your own domain is called `DomainHosting`. It is written into the boot configuration during activation, and after the first boot it is stored in system-config under `system/domain_hosting`. The default domain has no such entry.

### Committing the activation

The interaction between the activation page and the activation service is:

1. `prepare_active_documents`: from the owner document, the name and the access mode, the server generates the Zone boot document, the device document and the device mini document. A Zone set up by the activation page has only one OOD, always named `ood1`.
2. The owner signs these documents with their private key (in a wallet, or with the recovery phrase through `sign_web_active_documents`), and `assemble_zone_document` then assembles the signed Zone document.
3. `commit_active`: the server verifies all documents again; for your own domain, it checks DNS again; through SN it publishes the Zone document and the device document (and the owner document when it needs updating) to BNS, and waits until it can read the same content back from BNS; it registers the device as online with SN and gets back the Zone information that SN assigns, such as the relay; when the domain is managed by SN and the certificate is issued automatically, it confirms that SN's certificate challenge works. Only when all of this succeeds does it write the local files.
4. About 2 seconds after the files are written, node-daemon exits and the system service starts it again. This time it can read `node_identity.json` and goes into normal boot. After the commit, the activation page waits 2 minutes, then checks every 5 seconds whether the Zone is reachable, until the 5th minute at most.

Files written by activation:

| File | Content |
| --- | --- |
| `security/<device hostname>/authentication.private.pem` | The device's Ed25519 private key |
| `local/identity/<device hostname>/did.json`, `device_doc.jwt`, `device_mini_doc.jwt` | The device document (JSON and the JWT signed by the owner) and the mini document |
| `security/start_config.json` | Boot configuration: the owner document, the JWT of each document, the admin password hash, guest settings, enabled features, and `domain_hosting` for your own domain. Used to generate the system-config content at first boot |
| `etc/zone_document.jwt` | The Zone document signed by the owner |
| `etc/<Zone hostname>.zone_lkgs.json` | The Zone document signed during activation, kept as the Last Known Good State (see below) |
| `etc/sn_zone_info.json` | Zone information returned by SN; `relay_sn` in it is the SN that actually does the relaying |
| `etc/node_gateway_params.json` | Local gateway parameters: device DID and rtcp port |
| `etc/host_account.json` | The local account the owner designated for Agents (only when an account was designated) |
| `etc/node_identity.json` | Zone DID, owner DID, owner public key, device name, device DID |

When you use your own domain, the DNS provider's token is stored in `security/dns_credentials/`, and an uploaded certificate is stored in directories named after the domain under `local/identity/` and `security/`. node-daemon decides whether the device is activated by whether `node_identity.json` exists, so it is the last identity file written.

You can also activate without SN, provided you have a fixed public IP and your own domain: run `buckyos provision activate` on the device (for its arguments, see `buckyos provision activate --help`). It generates the owner and device keys and documents locally, writes the same identity files, and writes the Zone document as `etc/<domain>.zone.json`. You manage the DNS records and certificates yourself; see "Offline activation without SN" in the [Enterprise deployment guide](../sdk/enterprise/deploy.md). `buckyos provision status --root <runtime directory>` lists whether the activation files are complete, following the layout of that command.

## Boot: restoring trust

### Boot sequence

After activation, node-daemon works in the following order at each boot (`async_main` in `src/kernel/node_daemon/src/node_daemon.rs`):

```mermaid
sequenceDiagram
    participant ND as node-daemon
    participant Net as BNS / DNS / SN
    participant GW as cyfs-gateway
    participant SC as system-config
    participant SCH as scheduler --boot
    ND->>ND: Read node_identity.json, set the owner public key as the local root of trust
    ND->>ND: Read the local device document and private key
    ND->>Net: Resolve and verify the Zone document (or use the last accepted version directly)
    ND->>ND: Determine this node's role from the Zone document
    ND->>GW: Write the boot-time gateway configuration, start cyfs-gateway
    alt This node is an OOD
        ND->>SC: Start system-config (3200), register this device
        ND->>SC: Read boot/config
        opt Missing, and this node is the first OOD
            ND->>SCH: Run scheduler --boot
            SCH->>SC: Write the initial configuration, refresh trust keys
        end
    else Ordinary node or standalone ZoneGateway
        ND->>GW: Log in to system-config on the OOD, forwarded through local port 3180
    end
    ND->>ND: Enter the main loop, converge local state from system-config
```

Step by step:

1. Read `etc/node_identity.json`. If it cannot be read, enter activation mode when started with `--enable_active`; otherwise report an error and exit.
2. Build a minimal owner document from the owner public key and lock it into this process's name resolver. From then on, the owner document is always resolved locally, never online.
3. Read the local device document and the device private key, and write `etc/node_gateway_params.json`.
4. Get and accept the Zone document (next section).
5. Determine this node's role from the OOD list in the Zone document: OOD, ZoneGateway (an external entry point that is not an OOD), or ordinary node.
6. In a multi-OOD Zone, OODs start the LAN discovery service; when needed, the node looks for other OODs on the LAN (see "How OODs find each other").
7. Generate the boot-time gateway configuration and start cyfs-gateway (the gateway process on the node; see [Kernel: cyfs-gateway](kernel-gateway.md)). This way, before the scheduler has produced the formal configuration, the local `127.0.0.1:3180/kapi/system_config` can already be forwarded to the OOD.
8. Set the environment variables `BUCKYOS_ZONE_DOC` (the Zone document as JSON) and `BUCKYOS_THIS_DEVICE` (the local device document as JSON), and use the device private key to issue the token used during boot.
9. An OOD starts its local system-config and waits for it to be ready (60 seconds at most), then reads `boot/config`; an ordinary node logs in to system-config on the OOD through the local gateway, retrying every 5 seconds on failure.
10. Stop the LAN discovery service, register the local `http://127.0.0.1:3180` as the fast path for this Zone's name resolution, and enter the main loop.

### Getting the Zone document

The Zone document describes the Zone's topology: which OODs it has, what role each plays, which SN it uses, and which node is the external entry point. It cannot be handled as an ordinary DID resolution: when you resolve someone else's DID Document, their system is already running; you resolve your own Zone document in order to get your own system running, at a time when the Zone's own resolution service often does not exist yet. So this step has two layers: the resolution layer finds and verifies candidate documents, and the boot state machine decides whether to accept them (`boot_resolve_zone_document` in `src/kernel/node_daemon/src/zone_boot_resolve.rs`).

The following sources are checked in order:

1. The debug override file `etc/<Zone hostname>.zone.json`. When it exists, it is used directly, with no network discovery, and it does not take part in the state evolution that follows. `buckyos provision activate` and the development environment configuration both use it.
2. The Last Known Good State (LKGS for short), i.e. `etc/<Zone hostname>.zone_lkgs.json`, which stores the last accepted Zone document. Without it, this is a First Boot; with it, a Warm Restart. Nodes activated through the activation page write the LKGS during activation, so even their first power-on is treated as a warm restart.
3. Network discovery, taking the first successful result in order, each step taking at most 10 seconds:
   - the `resolve_did` resolution pipeline: `did:bns` queries BNS, `did:web` queries `https://<domain>/.well-known/`, plus the local DID cache;
   - querying the boot records in DNS TXT directly, verifying them with the local owner public key and converting them to a Zone document. This step does not depend on the Zone's own HTTPS service.

The LKGS is written at activation because at first boot the Zone is not up yet, and an HTTPS request to its own domain may hang until it times out (for example when the router does not support loopback access to its own public IP), while the document that activation has just signed, and confirmed by reading it back from BNS, does not need to be discovered again.

Wherever a network candidate comes from, it must pass the same checks: it must be a JWT that verifies with the owner public key in `node_identity.json` (unsigned JSON is always rejected); its `id` must be this Zone's DID; the owner must match; and the key the document declares must be exactly the owner public key stored locally. Local files (the debug override file, the LKGS) are trusted at the same level as `node_identity.json` and may be JSON, but they must also pass the last two checks, so that a node re-activated into another Zone does not read old state. The trust anchor of boot is the owner public key established at activation, not an HTTPS certificate.

### Acceptance rules

Once it has a candidate document, the state machine handles it according to the boot type:

| Case | First boot | Warm restart |
| --- | --- | --- |
| Resolution failed, wrong signature, DID mismatch | Boot fails | Ignored; boot continues with the LKGS |
| Same as the LKGS | — | Used |
| Issue time (`iat`) older than the LKGS | — | Treated as a rollback, ignored |
| Same `iat` but different content | — | Treated as a version conflict, ignored |
| No OOD in the new document | — | Ignored |
| Change between 1 OOD and several OODs | — | Ignored: switching between single-machine mode and a consensus cluster cannot happen automatically at boot |
| This node's role changed (between OOD, ZoneGateway and ordinary node) | — | Ignored: it could leave the system without a management entry point |
| Other changes (for example 3 OODs becoming 5) | — | Accepted, written to the LKGS |
| Resolution succeeds at first boot | Accepted, written to the LKGS | — |

When a candidate is ignored, the log records the `iat` of the candidate and of the LKGS, and the reason. The principle is: the state of the last successful run is more trustworthy than any newly obtained state, and a new document is only accepted if the current state can transition to it smoothly. The goal is not to be conservative, but to make sure that a remote system can still be managed after any configuration update.

When this node is the only OOD in the Zone, boot does not depend on other devices, and waiting for network resolution would only slow down boot when the network is down. Such a node boots directly from the LKGS and moves resolution to the background: it resolves once right after boot, then once an hour, backing off from 30 seconds to 10 minutes on failure. Background resolution bypasses the local Zone resolver and resolution cache (which hold the document loaded at boot); an accepted result is written to the LKGS and takes effect at the next boot, with a warning log entry recording the changes in `iat`, OOD list and SN. Nodes with other roles and nodes in multi-OOD Zones need the current OOD list to enter the Zone, so they still resolve before booting.

The owner public key is the root of trust of the whole Zone; internal permissions and signature verification all depend on it. If the owner document were resolved online at boot, then once it was changed by mistake or replaced, the whole system could become unmanageable. So during boot only the owner public key in `node_identity.json` is used.

> **Planned:** Changing the owner key needs a controlled maintenance procedure: stop the Zone, enter maintenance mode, replace the owner information in each node's `node_identity.json`, verify, and start again. No such command is provided yet.

### Boot records in DNS

DNS TXT records have a length limit, so a Zone's boot information in DNS is split into three records:

- `BOOT=`: the Zone boot document (a JWT signed by the owner), containing the OOD list, SN and validity period;
- `PKX=`: the x component of the owner public key, which resolvers use to self-verify `BOOT`;
- `DEV=`: the device mini document of the entry node (a JWT signed by the owner), with fields needed during boot such as the rtcp port.

SN answers these three records from the documents on BNS; users do not write them. Your own domains managed manually or through a DNS API do not have these three records, and their first boot relies on the LKGS written during activation. Note that these are not the same as `_pkx.<domain>`, which proves domain ownership.

The OOD list in the Zone boot document uses a compact description string with the grammar `[#|$]<name>[:<IP>][@<net_id>]`:

| Prefix | Meaning |
| --- | --- |
| None | Both an OOD and able to act as the external entry point |
| `#` | Only an external entry point (ZoneGateway), not an OOD |
| `$` | Only an OOD, does not act as the external entry point |

An entry with an IP but no `net_id` is treated as `wan`. For example, `["$ood1", "#gate1:203.0.113.7"]` means that `ood1` on the internal network only acts as an OOD, and `gate1` on the Internet is only the entry point: a cheap cloud server can be the ZoneGateway, so the Zone does not depend on the SN relay. The first entry in the list that can act as the entry point is the default ZoneGateway.

## First boot: generating `boot/config`

After an OOD starts system-config (port 3200), it first registers the local device document and device information in it, then reads `boot/config`. If this key does not exist, the Zone has never been initialized, and the BOOT_INIT flow begins:

1. Only the first OOD in the OOD list performs initialization; the other OODs check every 5 seconds and wait for it to finish. With several OODs, the first OOD also waits until all OODs have registered their device information.
2. node-daemon runs `scheduler --boot` (`src/kernel/scheduler/src/main.rs`). The scheduler reads the Zone document from `BUCKYOS_ZONE_DOC`; if `boot/config` already exists, it refuses to run, to avoid overwriting a Zone that is already initialized.
3. The scheduler renders the initialization template with `security/start_config.json` (`security/scheduler/boot.template.toml` first, otherwise `etc/scheduler/boot.template.toml`), adds the Zone configuration, the verify-hub keys, the core service definitions, the default users and the node config of the OODs, and writes them into system-config one by one. The writes use "create", so any key that already exists makes initialization fail. Among them, `boot/config` stores `ZoneConfig`: a public Zone document plus internal fields such as the verify-hub public key.
4. The scheduler runs one scheduling round, then has system-config refresh its trust keys: the owner public key and the verify-hub public key are added to the trust list. verify-hub is the service that handles unified login and issues session tokens; from then on, services access system-config with the tokens it issues.

If initialization fails, node-daemon waits 5 seconds and retries. Once it succeeds, node-daemon reads `boot/config`, sets the environment variable `BUCKYOS_ZONE_CONFIG`, and enters normal operation.

Before verify-hub runs, nobody can get a session token, so system-config is in bootstrap mode while there is no `boot/config`: it only accepts bootstrap assertions signed by the local node-daemon with the device private key, and only allows the operations needed for initialization; once the trust keys are refreshed, this mode is closed for good. For details, see "Bootstrap mode" in [Kernel: system-config](kernel-system-config.md).

So `boot/config` is not just Zone information; it is also where system-config's trust list comes from. When it is missing or damaged, the result often shows up as many permission errors that seem unrelated.

## How OODs find each other

In a multi-OOD Zone, an OOD has to establish rtcp tunnels with the other OODs when it boots. The difficulty is that it knows the other OODs' names, but not their current IPs. The address sources are:

- LAN discovery: with several OODs, OODs run a discovery service on UDP port 2980 (the same port number as rtcp's TCP 2980, but a different protocol). The searcher broadcasts a request every 2 seconds on the IPv4 broadcast address of each network interface, and waits at most 3 seconds. Requests and responses both carry a signed identity; a response contains the other OOD's device document signed by the owner, which the searcher verifies with the owner public key, confirming that it belongs to the same owner. The results are written to the local `local/node_daemon/finder_cache.json` and are valid for 7 days; when broadcasting fails, the cache is used. An OOD stops the discovery service once it has finished booting.
- The IP carried in the OOD description string of the Zone document, and the owner-signed IP in the device document.
- The results of DNS and SN queries.
- After boot, the device information each node reports in system-config (`devices/<node name>/info`).

From these, node-daemon generates the boot-time routing table `etc/node_gateway_info.json` for the local node: for each other OOD there is a direct candidate `rtcp://<OOD name>.<Zone hostname>/`; when the Zone has an SN and neither the local node nor the target is `wan`, a backup candidate relayed through SN is added. In the relay candidate, the rtcp tunnel is still established end to end with the target device's identity, and SN only carries the encrypted data. Service selection for system-config points to port 3200 on all OODs. Tunnel targets that must be kept open are written to `etc/node_gateway.json`: the other OODs, entry nodes that are not OODs, and the SN relay when the local node is not `wan`.

The gateway only chooses among the candidates this routing table gives, and never invents a relay path itself; for the candidate format and the selection rules, see "Service selection" in [Kernel: cyfs-gateway](kernel-gateway.md). After boot, the scheduler regenerates the routing table of each node from the network observations the nodes report, overwriting the boot-time version.

> **Planned (partly implemented):** Zones with 2n+1 OODs cannot fully run yet. What is implemented: role detection, LAN discovery, long-lived tunnels and relay candidates between OODs, and initialization done once by the first OOD. What is not implemented: system-config is currently single-machine storage with no data replication between OODs, so each OOD reads and writes its own local system-config; there is also no constraint yet that an OOD only starts system-config after establishing tunnels with at least n other OODs.

## The role of SN in boot

During boot, SN does three things:

- Answering boot records: for the default domain and domains managed by SN, SN answers the `BOOT`, `PKX` and `DEV` records and the address records from the documents on BNS.
- Relaying: when the local node is not `wan`, cyfs-gateway keeps an rtcp tunnel to SN, and requests from outside the Zone come in through this tunnel. The target is `relay_sn` in `etc/sn_zone_info.json` first, or `sn` in the Zone document when that is empty. Once running, node-daemon refreshes this information from SN every hour, backing off from 15 seconds to 5 minutes on failure; when `relay_sn` changes, it restarts cyfs-gateway to update the tunnel.
- Online registration: the node reports its online state and addresses to SN, and SN answers dynamic addresses from them.

"Whether traffic is relayed through SN", "whether SN answers addresses" and "whether SN answers certificate challenges" are three independent things: the first depends only on the access mode, the other two on who resolves the domain. So `wan` can also use a domain managed by SN, with SN answering the fixed IP and certificate challenges, but not relaying traffic. The only combination that uses no SN at all is "`wan` + your own domain + `buckyos provision activate`".

## How ordinary nodes join

Devices not in the OOD list are ordinary nodes; entry nodes with the `#` prefix, which are not OODs, follow the same path. When they boot, the Zone is usually already running, and they have only one goal: connecting to system-config.

1. Like OODs, they first get and accept the Zone document.
2. They look for OODs on the LAN. This way, even if the external entry point fails, the Zone can still be reached within the LAN.
3. They generate the boot-time routing table, pointing system-config to the OODs. An ordinary node keeps long-lived tunnels to at most 2 OODs, and a standalone entry node keeps them to all other nodes in the OOD list; when the local node is not `wan`, a tunnel to the SN relay is added.
4. They start cyfs-gateway, then log in through the local `http://127.0.0.1:3180/kapi/system_config`. The gateway forwards the request to the OOD over rtcp. While the gateway is not ready or the OOD has not started, they retry every 5 seconds.
5. After logging in, they get `ZoneConfig` and enter the main loop; from then on the scheduler delivers the formal gateway configuration.

> **Planned:** The user flow for adding a new device to an existing Zone as an ordinary node is not implemented: both the activation page and `buckyos provision activate` only create an OOD (`ood1`). The identity files an ordinary node needs can currently only be generated by development tools.

## Common problems

- First boot stuck at "boot resolve zone document failed": there is no LKGS, and no verifiable Zone document can be obtained from the network. Check whether `etc/` contains `<Zone hostname>.zone_lkgs.json`, and whether BNS and DNS are reachable.
- "NOT smoothly evolvable" in the log: the state machine rejected the new Zone document it resolved, and the system boots from the LKGS. This is expected behavior, and the log states the reason.
- `scheduler --boot` reports `boot/config already exists`: the Zone has already been initialized, or old data was restored into system-config. First find out why it exists, rather than deleting it.
- Many `NoPermission` errors after boot: first check whether `boot/config` is complete, since the trust list is generated from it.

## Implementation

- `src/kernel/node_daemon/src/node_daemon.rs`: the boot sequence (`async_main`), starting system-config and initializing `boot/config`, ordinary node login, gateway configuration sync and SN information refresh in the main loop
- `src/kernel/node_daemon/src/zone_boot_resolve.rs`: discovery, verification and acceptance rules of the Zone document, reading and writing the LKGS, installing local trust in the owner, background refresh
- `src/kernel/node_daemon/src/boot.rs`: role detection, finding OODs on the LAN, the boot-time routing table and long-lived tunnel targets
- `src/kernel/node_daemon/src/finder.rs`: LAN UDP discovery and `finder_cache.json`
- `src/kernel/node_daemon/src/sn_zone_info.rs`: `sn_zone_info.json` and choosing the SN relay
- `src/kernel/node_daemon/src/active_server.rs`: the activation service (port 3182), preparing and committing activation documents, writing the activation files
- `src/kernel/node_daemon/src/domain/`: record planning, checks, DNS API writes, certificates and runtime checks for your own domain
- `src/kernel/node_daemon/src/main.rs`: startup arguments such as `--enable_active`
- `src/kernel/node_active/`: the activation page (`src/startup.ts` is the boot check after the commit)
- `src/kernel/buckyos-api/src/device_identity.rs`: paths and writing of the identity files, the schema of the boot configuration
- `src/kernel/buckyos-api/src/domain_hosting.rs`: `DomainHosting` and `system/domain_hosting`
- `src/kernel/scheduler/src/main.rs`: `scheduler --boot`
- `src/kernel/scheduler/src/system_config_builder.rs`: the system-config content written at initialization
- `src/kernel/sys_config_service/src/main.rs`: bootstrap mode and trust key refresh
- `src/rootfs/etc/scheduler/boot.template.toml`: the initialization template
- `cli/modules/provision.ts` and `src/provision_activate.ts` in the websdk repository: command-line activation with `buckyos provision`
- `src/active.ts`: the command-line activation script in this repository, which does the same thing as `buckyos provision activate`
- `src/name-lib/src/zone.rs` in the buckyos-base repository: the Zone boot document and the OOD description string
- `src/name-client/` in the buckyos-base repository: the DID resolution pipeline and parsing of the DNS TXT boot records (`src/provider.rs`)

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [Special handling of resolve-did-document during BuckyOS booting](<../design/arch/BuckyOS Booting阶段 resolve-did-document的特殊处理说明.md>)
- [Zone Boot Config and ZoneGateway](<../design/arch/gateway/zone-boot-config与zone-gateway.md>)
- [How the Boot Gateway configuration is generated](<../design/arch/gateway/boot_gateway的配置生成.md>)
- [Device activation protocol](../design/设备激活协议.md)
- [Chapter 3: Starting your own Zone](<../design/sdk/introduce/Chapter3 Start zone.md>)
