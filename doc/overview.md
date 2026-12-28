<!-- source: doc/zh_CN/overview.md blob: 1827b402f689dacd2efc9b20a4e000a985390383 -->
# BuckyOS overview

This is the entry point to the BuckyOS documentation, written for engineers and third-party developers who are new to BuckyOS. After reading it, you will know what BuckyOS is and who it is for, know a few core concepts such as Zone, OOD and DID, understand which layers the system is made of and how it differs from systems you already know, and know which article to read next.

## What BuckyOS is

BuckyOS is an open-source personal AI operating system. It organizes the devices owned by one person (or a family, or a small team) into a Zone, that is, a personal cloud controlled by its owner, and on that Zone it manages identities, apps, data and AI Agents in one place.

Today, most people's identities, data and everyday services live on platforms. BuckyOS aims to let ordinary people own their identities, services and data without depending on a platform, and to let AI Agents work on the user's own devices, with the user's own data.

Its users are ordinary people with no operations skills, so "zero operations" is the first design constraint: activation, networking, certificates, upgrades and permissions, the things an administrator usually handles, must all be done by the system automatically.

BuckyOS comes in several forms:

- Standard Edition: preinstalled at the factory by hardware vendors, for individuals and families. "BuckyOS" without a suffix means this edition.
- BuckyOS Enterprise: deployed for organizations by system integrators, with support for multiple users; its kernel is the same as the Standard Edition's.
- BuckyOS Desktop: a desktop app installed on Mac and Windows; it is always a single-node Zone.

Beyond these users, the readers also include third-party developers who build apps, Agents and extensions for BuckyOS, and contributors to the system itself.

## Core concepts

Zone: a logical cloud owned by a user, and the basic scope that BuckyOS manages and schedules. A Zone has one owner, one domain name (for example `test.buckyos.io` in the development environment) and a group of devices. Apps are accessed through subdomains of the Zone domain, for example `https://<app-name>.<zone-domain>/`.

Nodes and OODs: each device in a Zone is a node. An OOD (Owner Online Device) is a node that hosts the Zone's core services (system-config, the scheduler, verify-hub and others); the other nodes run apps and services. In the current implementation, a Zone has one OOD.

> **Planned (partly implemented):** A Zone can have 2n+1 OODs, with the core state replicated among them, so that the Zone stays available when a minority of the OODs fail. What is implemented is mutual discovery and encrypted tunnels between OODs; the system-config on each OOD is still independent single-machine storage, and OODs do not replicate data between them.

ZoneGateway and NodeGateway: the ZoneGateway is the Zone's entry point from outside. It handles public access, TLS termination and routing by subdomain, and the role is usually taken on by an OOD. The NodeGateway is the local gateway on each node, that is, the local cyfs-gateway; its single entry point is `http://127.0.0.1:3180`. To call a system service on another node, a program only needs to access `http://127.0.0.1:3180/kapi/<service_name>` on its own machine; the gateway forwards the request through an encrypted tunnel to the node where the service runs.

SN (Super Node): a helper node on the public internet that provides dynamic DNS, certificate challenges and relay for Zones without a public IP. The SN is optional.

DID: decentralized identifier. Owners, devices, Zones, Agents and apps each have their own DID, for example `did:web:ood1.test.buckyos.io` for a device. The DID Document that a DID resolves to contains public keys, which devices use to authenticate each other. Identity in BuckyOS does not depend on any platform account.

## Layers

BuckyOS is divided into four layers; each layer depends on the layers below it:

- Protocol layer: protocols that also hold between Zones, and between a Zone and the outside world, including DID for identity, the BNS name system, the DID-based tunnel protocol rtcp, and the content network protocol CYFS.
- Kernel: what must work before a Zone can run, including node-daemon and cyfs-gateway on each node, plus system-config, the scheduler, verify-hub, storage, and communication mechanisms such as kRPC.
- Frame services: general capabilities above the kernel that many apps share, such as AICC (the single entry point for AI calls), the message center, the file service and the app repository.
- App layer: apps and Agents that users install, and extension packages installed into individual services.

The whole system runs on a simple control loop: system-config stores the entire state of the Zone; the scheduler derives from it what each node should run, where services are and who has which permissions, and writes the results back to system-config; node-daemon on each node reads its own part of the configuration and brings the node to the target state.

For the details of each layer and how they depend on each other, see [Layered design](architecture-layers.md).

## How it differs from common systems

| Compared with | What they usually do | What BuckyOS does |
| --- | --- | --- |
| Self-hosted services on a single machine | One machine runs several services; accounts, certificates, backups and upgrades are each managed separately, and a person keeps it all running | Several devices form one Zone; login and permissions are provided by the system, so apps do not need their own account systems; the apps each user installs are separate instances; installation and upgrades go through the system's package management and scheduling |
| Kubernetes | Desired state plus controllers that converge to it; assumes a stable data-center network and an operations team; the scheduler mainly decides placement, while service discovery, network exposure and permissions are handled by separate components | Also desired state plus convergence, but the scheduler derives instance placement, service addresses, permission policies and gateway configuration in one pass and writes them back to the same KV store; devices are assumed to be behind NAT with no public IP, so gateways and tunnels are on the main path; the goal is to need no operations staff |
| Home NAS | A single device; external access relies on the vendor's cloud relay or on manual port forwarding | Several devices are managed as one Zone; external access, LAN access and access across network segments all go through gateways and the shared service info; the Zone has its own domain name and certificates |
| P2P apps | Each app brings its own node discovery, identity and NAT traversal | DID identity, encrypted tunnels across NAT and content addressing are provided by the system; the app itself can be an ordinary HTTP service |

One more difference: calls inside a Zone are authenticated too. System service interfaces require the caller to present a session token issued by verify-hub, and then check against the permission policy "which user, through which app" is doing the operation; forwarding between nodes goes through encrypted tunnels. BuckyOS does not treat "being on the internal network" as a reason for trust. For the details of permission boundaries and the current exceptions, see [Permissions and privacy](permission-and-privacy.md).

## AI OS

The AI OS is the part of BuckyOS that makes Agents first-class citizens: each Agent has its own DID, is loaded and run as an app by the Agent runtime OpenDAN, calls models through AICC, and works with people in AiWorkspace (AI workspace). See [AI OS overview](aios-overview.md).

## What to read next

- To understand how the system is built: start with [Layered design](architecture-layers.md), then read [Kernel: system-config](kernel-system-config.md), [Kernel: scheduler](kernel-scheduler.md) and [Kernel flow: boot](flow-boot.md).
- To understand networking and identity: [Protocol layer: the Free Internet](protocol-open-internet.md), [rtcp: TLS based on DIDs](rtcp.md), [Permissions and privacy](permission-and-privacy.md).
- To develop apps: [BuckyOS in brief](../sdk/buckyos-in-brief.md), [Setting up the development environment](../sdk/dev-environment.md), [App types: which one to build](../sdk/app-types.md); for how the system hosts each kind of app, see [App layer: app categories](app-layer.md).
- To learn about Agents and AI: [AI OS overview](aios-overview.md).
- When you meet an unfamiliar word: [Glossary](glossary.md).

## Implementation

- `src/kernel/`: kernel services and libraries
- `src/kernel/node_daemon/`: node-daemon, the converging process on each node
- `src/kernel/sys_config_service/`: the system-config service
- `src/kernel/scheduler/`: the scheduler
- `src/kernel/verify_hub/`: verify-hub, login and session tokens
- `src/kernel/buckyos-api/src/runtime.rs`: service discovery and the NodeGateway default entry point `3180`
- `src/kernel/buckyos-api/src/rbac_config.rs`: the default permission policy
- `src/frame/`: frame services
- `src/apps/`: built-in app packages
- cyfs-gateway repository: gateway, rtcp, BNS, SN
- `src/name-lib/` and `src/name-client/` in the buckyos-base repository: DID and name resolution
- cyfs-ndn repository: CYFS and NamedStore

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [Guide to the system architecture design](../design/arch/README.md)
- [Overview and design differences](../design/arch/01_overview.md)
- [Network and access](../design/arch/06_network_and_gateways.md)
- [Identity and permissions](../design/arch/07_identity_and_rbac.md)
