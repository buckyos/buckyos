# BuckyOS Beta2.2 (0.7.1)

**English** | [简体中文](README_zhCN.md) | [Français](README_fr.md)

BuckyOS is an open-source personal AI operating system. Install it on a PC you already have, and that PC becomes your personal AI server: it keeps your files, photos and messages, and runs a Personal Agent that works for you. You open it from any browser, or from your phone. Your devices, applications, data, and AI agents come together in a **Zone**: a personal cloud under your control.

![A tour of BuckyOS: the desktop, the Personal Agent, AI Workspace, HomeStation, Agent Browser, Files, AI Center, and the phone layout](doc/images/readme-tour.gif)

**[Download BuckyOS for Windows and Mac](https://buckyos.ai/download/)** · [User guide](https://buckyos.ai/guide/) · [Build from source](#getting-started)

The current source tree targets **Beta2.2 / 0.7.1**. From 0.7.0, the first public release, you can upgrade by installing a newer release over the existing one. Pre-release builds earlier than 0.7.0 must be uninstalled first.

## Features at a glance

The screenshots below come from a running Zone with sample data.

### Personal Agent

![The Personal Agent: a chat that starts a task, a question card, the delivered plan, Goals and skills, memory and sessions, and the Agent's browser](doc/images/readme-agent.gif)

You create your own Agent from the built-in Jarvis template and talk to it in MessageHub.

- **Ask in plain words.** The Agent asks about what it cannot decide for you, in cards you answer with one tap. Then it does the work and sends back the result with its files.
- **Goals keep running.** A Goal is something the Agent looks after over time, such as keeping your reading sources up to date. It checks each Goal on a schedule.
- **Skills and memory.** Skills are plain-text manuals that teach the Agent a kind of task. The Agent also remembers what it learns about you and your work, and you can read that memory.
- **Its own browser.** In Agent Browser the Agent reads the sites you follow and carries out tasks on web pages. You can open a page there yourself and hand it over.

### AI Workspace

![AI Workspace: the template picker, a business analysis canvas, and a wish block with the tables, chart and summary it produced](doc/images/readme-workspace.gif)

A workspace is a canvas that you and your Agent edit together, with tables, rich text, charts, mind maps and to-dos. Write what you want in a wish block, and the Agent turns that sentence into a program that fills in the results and can run again when the data changes. Templates give you a starting point: quarterly business analysis, team trip, long read, short film, and more. For how it works, see [AiWorkspace](doc/aiworkspace.md).

### Files, HomeStation and messages

![Files with a document folder, a PDF preview and a photo folder, and the HomeStation feed](doc/images/readme-zone.gif)

- **Files and Preview.** Documents, photos and media stay on your own machine. Browse them from any device, preview them in the desktop, and share them with a link.
- **HomeStation.** Your home page and feed. Publish from your own Zone, follow people in other Zones as well as RSS and web sources, and read the articles your Agent collects.
- **MessageHub and My Network.** Message people and Agents, and manage your contacts, friends and groups.

### AI Center and Settings

![AI Center routing, providers and usage, and the storage and appearance pages of Settings](doc/images/readme-control.gif)

- **AI Center.** Connect the model providers you choose, or run local models on your own hardware. Decide which model handles each kind of work, such as chat, planning, coding or writing. Every model call is recorded with who made it and what it cost.
- **Settings.** See what each app stores for you, set privacy and file permissions, and choose the theme, language and desktop background.

## Documentation

| | |
| --- | --- |
| [Architecture](doc/README.md) (`doc/`) | How BuckyOS is designed: the protocol layer, the kernel, frame services, applications and the AI OS. Start with the [overview](doc/overview.md). |
| [Developer documentation](sdk/README.md) (`sdk/`) | For third-party developers: [BuckyOS in brief](sdk/buckyos-in-brief.md), [setting up a development environment](sdk/dev-environment.md), [choosing an app type](sdk/app-types.md), and [deployment and operations](sdk/enterprise/README.md). |

Both are written in Chinese first and translated into English and French; an article not yet translated is marked *Chinese only* in its directory page. The internal design documents of each module are in [`design/`](design/README.md) (Chinese, may lag behind the code); contributor workflows are in [`harness/`](harness/README.md) and [`AGENTS.md`](AGENTS.md).

## What's in Beta2.2

- **Web Desktop and Control Panel**: a shared desktop with application windows, Settings, Users & Agents, AI Center, Task Center, and application management.
- **FileBrowser and Preview**: built-in file browsing and preview interfaces. FileBrowser connects to `nfs-server` for file operations; background copy jobs use Task Manager.
- **MessageHub and Message Center**: a built-in messaging app backed by `msg-center`, with conversation history, attachments, read state, and session archive/restore/delete. The service provides DID-based mailboxes, contacts, self-hosted groups, native messaging, and a Telegram tunnel. My Network manages contacts, friends and groups.
- **HomeStation**: each user's home page and feed, backed by `homestation`. Users publish content and follow publishers in other Zones, RSS feeds and web sources; what arrives is filtered into a reading list.
- **OpenDAN and Jarvis**: OpenDAN is the Rust agent runtime, supporting configurable session classes and behavior loops, memory and workspace tools, message/event routing, delegated tasks, and requests for human input. Agents pursue Goals on a schedule and learn kinds of tasks from skills, which are plain-text manuals. Jarvis is the built-in Agent template, packaged as a versioned `.pikg` application; its prompts, behaviors, and translations live in [`src/apps/jarvis_agent/agent`](src/apps/jarvis_agent/agent).
- **Agent Browser**: a browser the Agent operates, with a desktop app where the owner opens pages, hands over tasks and manages the reading sources that feed HomeStation.
- **AI Workspace**: the `aiworkspace` service and its desktop app: a structured workspace that people and Agents edit together, with wish blocks, templates and extension packages; see [AiWorkspace](doc/aiworkspace.md).
- **AI Compute Center (AICC)**: provider and model management, logical model routing, usage logging, and adapters for text and media capabilities. `local-models` runs models on the Zone's own hardware. AI Center exposes these controls in the desktop.
- **Workflow and Task Manager**: workflow definitions and runs, scheduled tasks, task progress/control, and human approval or intervention. Workflow and OpenDAN integrate with Task Manager and `kevent` to exchange task updates.
- **Application delivery and SDK/CLI**: `.pikg` packages, validated installation plans, per-user application instances, and gateway routing; see [app types](sdk/app-types.md). The TypeScript SDK and `buckyos` CLI are built together and bundled into the system; Rust services use `buckyos-api`.
- **System infrastructure**: `system-config`, the scheduler, and `node-daemon` manage desired state and deployment; `verify-hub` and RBAC handle login and authorization. `kmsg` and `kevent` provide messaging and event notification, while `repo-service` and named-object storage support content delivery.
- **Development workflow**: platform build/packaging pipelines, local development verification (DV) tests, and contributor guidance under [`harness/`](harness/README.md).

### Current boundaries and ongoing work

Beta2.2 is still being refined. The presence of a service or UI does not mean every planned capability is complete:

- Workflow's running service currently keeps definitions, runs, and its object store in memory. Schedule definitions are mirrored to Task Manager, but durable workflow recovery and the `func::*` path into the scheduler are still pending.
- The scheduler has FunctionObject/Thunk support, but its core still contains OPTask. The planned replacement with Function Instance is not complete.
- Telegram is the external message tunnel implemented in this repository. Lark and other external channels remain future work.

**Issues and pull requests are welcome. Help us build the next generation of personal AI operating systems.**

## Getting Started

We recommend developing the Windows version on Windows. If you work on Linux x64, you can also cross-compile a Windows x64 Lite development ZIP and use a Windows VM for testing. From the repository root, run `uv run src/tools/windows_dev/build.py --help` for build options.

The shortest path to a local development Zone on macOS or Linux. Requirements, Windows, other configurations and what each step does are in [Setting up a development environment](sdk/dev-environment.md).

```bash
# Clone the repositories side by side (main branch)
git clone --branch main https://github.com/buckyos/buckyos.git
git clone --branch main https://github.com/buckyos/cyfs-gateway.git
cd buckyos
python3 devenv.py            # prepares Rust, Node.js/pnpm, Deno, uv, Docker and other build dependencies
```

`devenv.py` installs uv and Deno under your home directory, and the terminal it ran in does not find them yet. Open a new terminal, change to the directory that holds the two repositories, and continue:

```bash
# Build and install cyfs-gateway
cd cyfs-gateway/src
uvx --from "buckyos-devkit @ git+https://github.com/buckyos/buckyos-devkit.git@main" buckyos-build
uvx --from "buckyos-devkit @ git+https://github.com/buckyos/buckyos-devkit.git@main" buckyos-install --app=cyfs-gateway

# Build BuckyOS
cd ../../buckyos/src
uv run buckyos-build.py

# Get the worker image that Agents and script apps run in; BuckyOS never pulls it (on ARM64: latest-aarch64)
sudo docker pull paios/aios:latest-amd64

# Install and start a preconfigured development Zone
uv run start.py --all
uv run check.py --wait 60
```

`start.py --all` is a fresh installation: it deletes and regenerates the configuration, identities, logs and caches. User data under `data/` and `storage/` is kept unless you add `--wipe-data`. Afterwards, use plain `uv run start.py` to install new build output and restart. The development Zone is `test.buckyos.io` with the owner `devtest`; see the [development environment guide](sdk/dev-environment.md) for how to open it and log in.

On a Mac, start Docker Desktop and run `docker pull` without `sudo`. On a Mac without a container runtime, skip the pull and add `--edition lite` to `start.py --all`. The Lite edition runs no containers, so it installs only static web apps and Deno script apps.

## BuckyOS Vision

- `Internet is BuckyOS`: Build a new dApp ecosystem on top of decentralized, and therefore necessarily open-source, infrastructure. Applications become more interconnected, more modular, and more AI-friendly. This should support applications an order of magnitude more complex than today’s while reducing both development and operational costs by an order of magnitude as well. (A 100x productivity gain.)
- The internet’s infrastructure should not be controlled by corporations. Decentralized infrastructure can eliminate platform taxes and unfair platform rules. Through token-based ownership, the base platform can be jointly owned by developers, evangelists, users, and capital, sharing revenue and agreeing on fairer platform rules together.
- The core logic behind `kill app` is "using LLMs to solve the scarcity of information filtering." Using AI to generate information is a need for a minority; using AI to filter information is a need for everyone. AI can apply common sense to help users filter the information they receive and address today’s echo-chamber problem. That has obvious value for users and a positive social impact. For the AI industry, the semantic network formed by linking every user’s KnowledgeBase through CYFS can also help LLMs produce better results on top of real-time, accurate information.

## The Next Generation of GPL: A New Open Source Collaboration Model

"Open source organizations have a long history and remarkable achievements. Practice has shown that better code can be written purely through collaboration in the virtual world. We believe software development is especially well suited to the DAO model. We call this kind of DAO, where decentralized organizations collaboratively develop software, SourceDAO." — from the CodeDAO White Paper ([https://www.codedao.ai](https://www.codedao.ai))

The BuckyOS open-source community operates as a DAO. Our goal is to solve the problem of open-source contributors giving without reward, or simply being exploited:

- Code mining: improve release quality through aligned incentives
- A GPL-like viral mechanism: create a shared-interest structure across upstream and downstream participants
- Automatic revenue sharing through smart contracts: contributors to foundational libraries that keep the world running should receive stable, long-term income because they have earned it

From a governance perspective, unified token ownership and aligned interests help users and developers reach rational decisions under a shared consensus. Even arguments remain arguments within the same community.

`Open, transparent, free to join and leave, and result-oriented`

SourceDAO is the open-source DAO smart contract built on these ideas. For more details, visit [https://dao.buckyos.org/](https://dao.buckyos.org/).

## Preliminary Version Plan

#### 2024

- **0.1 Demo:** 2.5% (Completed in June 2024)
- **0.2 PoC:** 2.5% (Completed in September 2024)
- **0.3 Alpha1:** 2.5% (Completed in December 2024)

#### 2025

- **0.4 Alpha2:** 2.5% (Completed in March 2025)
- **0.4.1 Alpha3:** 2.5% (Completed in September 2025)
- **0.5.1 Beta1:** 4% (Completed in December 2025)

#### 2026

- **0.6.0 Beta2:** 4% (Completed in April 2026)
- **0.7.0 Beta2.2:** 7.5% (Completed in December 2026)

#### 2027

- **0.8.0 Beta3:** 2.5% (Complete distributed kernel release, planned for the end of Q1 2027)

The goal of **0.8.0 / Beta3** is to deliver the complete distributed kernel. Development restarted at the end of 2026 on a three-month schedule. Work toward this release includes distributed storage integration, backup and recovery, data reliability, and system self-healing.

## License

BuckyOS first-party code is licensed under the GNU Affero General Public License, version 3 only (`AGPL-3.0-only`); see [LICENSE](LICENSE). Public related repositories, including buckyos-base, cyfs-ndn, cyfs-gateway, WebSDK and development/installer tools, license their own code under Apache-2.0. Third-party components retain their own licenses and notices; see [NOTICE](NOTICE).

When distributing binaries, provide the corresponding source and build materials required by the applicable licenses. Modified network-accessible BuckyOS versions must offer their corresponding source as required by AGPLv3 section 13. See [licensing and release materials](doc/licensing.md) for the release layout and extension-tool source bundles.

SourceDAO describes community governance; token donations are not a condition of the AGPL license.
