<!-- source: sdk/zh_CN/README.md blob: 48096b63a6d8807d8b25f2789b6a80b834b8dbb2 -->
# BuckyOS developer documentation

**English** | [简体中文](zh_CN/README.md) | [Français](fr/README.md)

Documentation for third-party developers: how to set up a development environment, and how to build and publish apps on BuckyOS. The articles match the current implementation; what is not implemented yet is in paragraphs marked “Planned”.

For how BuckyOS itself is designed, see the [architecture documentation](../doc/README.md).

## Hello BuckyOS

| Article | Contents |
| --- | --- |
| [BuckyOS in brief](buckyos-in-brief.md) | For a developer, how BuckyOS differs from “deploying to the cloud” |
| [Setting up the development environment](dev-environment.md) | Get a Zone that can install apps, the CLI and the SDK; build BuckyOS from source |
| [BuckyOS Runtime](runtime.md) | How an app gets its identity, logs in, and finds and calls system services |
| [Prefer TypeScript for development](typescript-first.md) | Why TypeScript is recommended and how to start |

## App types

| Article | Contents |
| --- | --- |
| [App types: which one to build](app-types.md) | The six app types compared, and how to choose |
| [AiWorkspace extensions](app-aiws-extension.md) | Write controls for AiWorkspace |
| [Static web apps](app-static-web.md) | Apps that are only a front end |
| [Script host apps](app-script-host.md) | Apps run by the system’s script host |
| [Porting an existing app](app-port-existing.md) | Package an existing server program as a BuckyOS app |
| [Self-host group extensions](app-self-host-group.md) | Write extensions for self-host groups |
| [Skills](app-skills.md) | Write, package and install skills for Agents |

## System capabilities for apps

| Article | Contents |
| --- | --- |
| [Embedding a conversation with an Agent in your app](app-conversation-embed.md) | Embed the system’s conversation view in your own page |
| [Sending notifications to users](app-notify.md) | How an app notifies users, and where users see it |

## Enterprise Edition and operations

| Article | Contents |
| --- | --- |
| [BuckyOS Enterprise](enterprise/README.md) | What the Enterprise Edition is and how it differs from other editions |
| [Enterprise deployment guide](enterprise/deploy.md) | Install, activate, add nodes, upgrade |
| [DNS API: how to get a token from each provider](enterprise/dns-providers/README.md) | How to get a token from each DNS provider when activating with a DNS API |
| [Custom certificates](enterprise/custom-cert.md) | Use a certificate you bought |
| [Paths and ports](enterprise/paths-and-ports.md) | Runtime directories and service ports |
| [Key data, backup and restore](enterprise/backup-and-key-data.md) | Which data to back up and how to restore it |

## Reference

- For now, the reference manuals of the SDK modules are in the buckyos-websdk repository: [doc/modules](https://github.com/buckyos/buckyos-websdk/tree/main/doc/modules).
- [Glossary](../doc/glossary.md)
