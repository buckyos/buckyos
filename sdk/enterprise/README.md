<!-- source: sdk/zh_CN/enterprise/README.md blob: ca2951b659768162cc2ce734c0c5cfffbe555a59 -->
# BuckyOS Enterprise

This directory is for system integrators and administrators who deploy and operate BuckyOS on servers. This page explains what BuckyOS Enterprise is, how it differs from the other two BuckyOS editions, what can be deployed today, and what each article in this directory covers.

## Three editions

First, two terms. A Zone is a logical cloud owned by a user. It is made of a group of devices that belong to the same owner, and it is the basic scope that BuckyOS manages and schedules. An OOD (Owner Online Device) is a node that hosts core services such as system-config (the Zone's configuration store) and the scheduler.

BuckyOS has three editions. Their kernel code is the same. They differ in how they are delivered and where they are used:

| Edition | Delivered by | Runs on | Typical users |
| --- | --- | --- | --- |
| BuckyOS Desktop | A desktop app the user installs | Mac, Windows | Individuals |
| BuckyOS (Standard Edition) | Preinstalled by the hardware vendor | Complete devices chosen by the vendor | Individuals and families, a few users |
| BuckyOS Enterprise | Deployed for an organization by a system integrator | The customer's existing servers, or newly purchased servers | Companies, teams, institutions; several users in one Zone |

"BuckyOS" without a suffix means the Standard Edition.

The Standard Edition and BuckyOS Enterprise have the same kernel. The difference is the delivery chain: the Standard Edition comes preinstalled from the vendor, and users handle day-to-day operation themselves; for BuckyOS Enterprise, the integrator chooses the hardware and deploys it on site, and customers are encouraged to have a part-time system maintainer. Both editions have user and permission management. BuckyOS Enterprise puts the emphasis on multiple users because of how it is used, not because of a difference in technical capability.

### Single node and cluster

BuckyOS Desktop is always a single-node Zone, and there is no plan to let several Desktop installations form a cluster. Cluster support reaches into almost every layer of the kernel: the scheduler, storage, the gateway, service high availability. Getting it right needs dedicated hardware and operational constraints. BuckyOS Desktop runs on a personal computer: when the computer is off, the Zone is offline, and more replicas would not help.

The Standard Edition and BuckyOS Enterprise can currently also only be Zones with a single OOD.

> **Planned (partly implemented):** The goal for the Standard Edition and BuckyOS Enterprise is a cluster: a Zone has 1 or 2n+1 OODs, at most 7; BuckyOS Enterprise starts with 3 OODs by default, for high availability. What exists today: the Zone document can list several OODs; with several OODs, the OODs discover each other on the LAN, set up rtcp tunnels between them, and the first OOD performs the initialization. What is not implemented yet: the system-config on each OOD is independent single-machine storage, and OODs do not replicate data between them, so a Zone with several OODs cannot fully run yet; there is no procedure to add a node to an existing Zone; backup and restore only support Zones with a single OOD. See [Kernel flow: boot](../../doc/flow-boot.md).

## What can be deployed today

Today you can install BuckyOS on a Linux server (x86_64 or ARM64) and, after activation, get a Zone with a single OOD. The kernel is the same as the future BuckyOS Enterprise, and the operational topics already apply: deployment, domain and certificates, paths and ports, backup and restore. The articles in this directory describe this kind of deployment.

> **Planned:** BuckyOS Enterprise as a product is still planned, including cluster deployments that start with 3 OODs by default and the cluster capabilities listed above.

## Articles in this directory

- [Enterprise deployment guide](deploy.md): server requirements, building and installing, activation, upgrade, uninstallation, and where to look when something goes wrong.
- [DNS provider setup](dns-providers/README.md): when you use your own domain and choose "DNS API", how to get a token from each DNS provider and where to enter it.
- [Custom certificates](custom-cert.md): when you need to upload your own certificate, which names the certificate must cover, and how to upload and replace it.
- [Paths and ports](paths-and-ports.md): what each subdirectory of the runtime directory holds, and which ports must be open to the outside.
- [Key data, backup and restore](backup-and-key-data.md): which data is key, how to back it up, and how to restore it to the same machine or another one.

To learn about BuckyOS itself first, read the [BuckyOS overview](../../doc/overview.md) and [BuckyOS in brief](../buckyos-in-brief.md).

## Implementation

- `src/kernel/node_daemon/src/active_server.rs`: the activation service; an activated Zone has only one OOD (`ood1`)
- `src/kernel/node_daemon/src/finder.rs`, `src/kernel/node_daemon/src/node_daemon.rs`: LAN discovery and OOD roles with several OODs
- `src/kernel/sys_config_service/`: system-config, single-machine storage
- `src/kernel/scheduler/`: the scheduler, which builds the node list from the devices registered in system-config
- `src/kernel/node_updater/src/backup/export.rs`: backup export, which refuses when the Zone document has more than one OOD
- `src/frame/control_panel/src/cluster_mgr.rs`: cluster information in the control panel; read-only, with no entry for adding nodes
