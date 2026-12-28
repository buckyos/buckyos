<!-- source: doc/zh_CN/README.md blob: 52202353b8eebf35f69138c36dcc723db9a9063b -->
# BuckyOS architecture

**English** | [简体中文](zh_CN/README.md) | [Français](fr/README.md)

How BuckyOS is designed, for contributors and developers who want to understand how it works. The articles match the current implementation; what is not implemented yet is in paragraphs marked “Planned”.

To develop apps on BuckyOS, start with the [developer documentation](../sdk/README.md).

## Overview

| Article | Contents |
| --- | --- |
| [BuckyOS overview](overview.md) | What BuckyOS is, its core concepts, and how it differs from common systems. Start here |
| [Layered design](architecture-layers.md) | The protocol layer, kernel, frame services and app layer, and how they depend on each other |
| The problem to solve: the Free Internet | In progress |
| The problem to solve: software in the AI era | In progress |
| [Protocol layer: the Free Internet](protocol-open-internet.md) | DID and BNS: identities and names that don’t depend on a platform, and a Zone anyone can reach |
| [Protocol layer: (Agent) Content Network](protocol-content-network.md) | How content is published, curated, consumed and attributed |
| [Kernel: system-config](kernel-system-config.md) | The Zone’s KV source of truth |
| [Kernel: scheduler](kernel-scheduler.md) | Derives each node’s target state from the current state |
| [Kernel: RDB, DFS and NamedStore](kernel-storage.md) | What kinds of data there are and where each kind lives |
| [Kernel: cyfs-gateway](kernel-gateway.md) | NodeGateway, ZoneGateway and tunnels |
| [Frame services](frame-services.md) | Boundaries and conventions of the system service layer above the kernel |
| [App layer: app categories](app-layer.md) | How the system hosts each kind of app |
| [AI OS overview](aios-overview.md) | Agent Loop, AICC, Agent tools, AiWorkspace and the Agent Network |

## Core components

| Article | Contents |
| --- | --- |
| [Kernel flow: boot](flow-boot.md) | A distributed system needs outside information to start: activation and boot |
| [Kernel flow: what drives the scheduler](flow-scheduler-loop.md) | What triggers a scheduling round and how the result converges on the nodes |
| [Kernel flow: kRPC end to end](flow-krpc.md) | A system call from login to return |
| [Kernel flow: kevent and kmsg](flow-kevent-kmsg.md) | Event notification and reliable messaging |
| [rtcp: TLS based on DIDs](rtcp.md) | Encrypted connections between devices without CA certificates |
| [CYFS protocol: the new Content Network](cyfs-protocol.md) | Object IDs, standard objects and `/ndn/` reads, and which parts are still planned |
| [Permissions and privacy](permission-and-privacy.md) | Identity, login, RBAC and the boundaries of user data |

## AI OS, AiWorkspace and system services

| Article | Contents |
| --- | --- |
| [xllm: LLM context](xllm-llm-context.md) | xllm overview; how the input of one model call is built |
| [xllm: Agent Runtime](xllm-agent-runtime.md) | How Agents are loaded and driven |
| [xllm: cmd_skills](xllm-cmd-skills.md) | How skill manuals work |
| [Agent Session: processes in the AI OS](agent-session.md) | The session model: state, input, control and recovery |
| [AiWorkspace: a higher abstraction for code agents](aiws-for-code-agents.md) | Why AiWorkspace suits code agents better for building apps |
| [AiWorkspace](aiworkspace.md) | A structured workspace that people and Agents edit together |
| [Default system services](system-services.md) | What each system service does, its entry point and where its data lives |

## Reference

| Article | Contents |
| --- | --- |
| [Glossary](glossary.md) | Terms in Chinese, English and French |
| [Licenses and distribution materials](licensing.md) | Licenses, the license material in release packages, and the corresponding source |
