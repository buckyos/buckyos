<!-- source: sdk/zh_CN/buckyos-in-brief.md blob: 3eaf178aa33c1345c06bcd81c4406822e1f38cae -->
# BuckyOS in brief

This article is for developers who plan to build apps on BuckyOS. After reading it you will know what BuckyOS is; how handing an app to BuckyOS to run differs from deploying a service to the cloud; what steps an app goes through from writing code to being used; and which documents to read next.

## What BuckyOS is

Most software today is a service: the program runs on the vendor's servers, and the data stays there too. BuckyOS moves this server-side environment onto the user's own devices. The user installs and activates BuckyOS and gets a Zone, then installs apps into the Zone and uses them from a browser or a client.

A few basic concepts:

- Zone: a group of devices that belong to the same owner, forming a logical cloud. It is the basic scope that BuckyOS manages and schedules. Each Zone has its own domain name (for example `test.buckyos.io`, used by the local development environment) and DID (decentralized identifier).
- Node and OOD: each device in a Zone is a node. The node that hosts the core services such as system-config and the scheduler is called the OOD (Owner Online Device). The simplest Zone has just one OOD.
- ZoneGateway and SN: ZoneGateway is the Zone's external entry point; it handles TLS termination and routing by subdomain. When a device has no public IP, an SN (Super Node) on the Internet helps with name resolution and relaying.
- System services: a set of services installed with the system, for example login and sessions (`verify-hub`), files (`nfs-server`), messages and notifications (`msg-center`), AI calls (AICC, AI Compute Center), tasks (`task-manager`) and the AI workspace (`aiworkspace`). Apps call them through the SDK.
- Desktop: open the Zone's root domain in a browser and you see the BuckyOS web desktop, which is also the control panel. An app can open in a Desktop window, or on its own under its own subdomain.

BuckyOS also includes OpenDAN, the runtime environment for Agents, and Jarvis, the Agent template that comes with the system. In BuckyOS, Agents are a role alongside users and apps; they are covered separately below.

## How it differs from "deploying to the cloud"

| | Deploying to the cloud | Installing into BuckyOS |
| --- | --- | --- |
| What the developer delivers | A running service | A `.pikg` package |
| Who runs and maintains it | The developer | The user's Zone: the scheduler decides which node runs it, and node-daemon starts it |
| How many copies | One deployment shared by all users | One per Zone, with one app instance per user in the Zone |
| Accounts | Built by the app, or third-party login | The Zone's accounts, with unified system login |
| Where the data lives | The developer's database | The user's Zone |
| Entry point | Your own domain | `<name>.<Zone domain>`; system services are at `/kapi/<service name>` |

### Apps are installed in the user's own Zone

Apps are delivered as `.pikg` packages. The Zone administrator installs them; the administrator's read-write Agents can also install packages whose risk level is not high on the owner's behalf. Once installed, the app becomes an app instance of some user, identified as `<AppId>@<user>`, for example `text-editor.buckyos.bns.did@devtest`.

The scheduler decides which node an app runs on, and node-daemon on that node keeps it in the desired state. Ports are not hard-coded: the package declares the port the service listens on inside the container or process, and the external address is assigned at installation and scheduling time.

This leads to a few design differences:

- There is no central server. The same code runs as a separate copy in many Zones, and each copy serves only one Zone's users.
- Upgrades are carried out by the user's Zone. The data directory is kept across versions, and the system provides no data migration hook: a new version has to handle old data itself at startup. The system does not roll back automatically after an upgrade; the administrator can go back to the previous version, but the data does not roll back with it.
- You cannot log in to the user's environment to troubleshoot. During development you debug on your own development Zone: view the system services' logs with `buckyos log`; the app's own logs are on the node that runs it (see [Script host apps: Logs](app-script-host.md#logs)).

### The user's identity and data

Accounts belong to the Zone, not to the app. The app does not need its own sign-up and login, and never sees the user's password: the page redirects through the SDK to the Zone's login page, returns to the app after a successful login, and later requests carry the session token issued by verify-hub.

The data also stays in the user's Zone. The app's own persistent data goes in the directory `BUCKYOS_DATA_DIR` given by the runtime environment, which is isolated per user and per app (on the host it is `$BUCKYOS_ROOT/data/home/<user>/.local/share/<AppId>/`) and stays the same across versions. The user's files, messages and so on belong to the user. When an app needs them, it declares permissions (`permissions`) in the package, for example `user/home` to access the user's home directory, or `msg-center/notify` to send the user notifications, and the administrator approves them at installation. When an app is uninstalled, the administrator must choose explicitly whether to keep or delete its data.

So design apps on the assumption that the data is in the user's hands: do not take "syncing data back to the developer's server" as a given.

### A single entry point and login in the Zone

All HTTP access in a Zone goes through the gateway (cyfs-gateway). Each app gets a subdomain of the form `<name>.<Zone domain>`, for example `text-editor.test.buckyos.io`; the name actually assigned is the one in `web_hosts` in the output of `buckyos app status`. System services are all mounted under `/kapi/<service name>` and can be reached under any app's subdomain, so when the SDK in a web page calls a system service, the request is same-origin.

For apps that do not allow guests, the gateway checks login before the request reaches the app: a browser that is not logged in is sent to the Zone's login page and redirected back after login. The app's server-side process does not go over the Internet; it reaches the NodeGateway of its node, and its identity comes from the environment variables that node-daemon injects when starting it. For the details of login, tokens and call paths, see [BuckyOS Runtime](runtime.md).

### Agents are first-class citizens

An Agent has its own DID and is loaded and run by OpenDAN. It belongs to a user (its owner) and acts for the owner within the permissions the owner grants: talking with the owner in MessageHub, reading and writing AiWorkspace (a structured workspace that people and Agents edit together), and calling system services.

Agents use the same tools as people: the `buckyos` command-line tool, and Agent tools written in TypeScript. For developers, this means:

- If your app's features can be used through an interface or a command, Agents have a chance to use them. The way to teach an Agent is to write a skill: a plain-text manual, packaged as `agent_skills` and installed into the Agent.
- Controls and templates written for AiWorkspace can be used by both people and Agents.
- Apps can use AI too: call the models configured in the Zone through AICC, or use xllm in the SDK to run an Agent loop with tools in a web page.

## From development to use

```mermaid
flowchart LR
  A[Choose a type] --> B[Write code with the SDK] --> C[Package with pikg] --> D[Install and test on a development Zone] --> E[Hand to users to install] --> F[Used by users and Agents]
```

1. Choose a type. Frontend only, a little backend, an existing server program, or controls for AiWorkspace: each has a matching type, see [App types](app-types.md).
2. Write code. Run `npm install buckyos` in your project; the same package provides the SDK and the `buckyos` command. TypeScript is recommended; for why, see [Prefer TypeScript for development](typescript-first.md).
3. Package. `buckyos pikg init` generates the packaging metadata `dapp_meta/`, `pikg build` and `pikg pack` produce the `.pikg`, and `pikg info` validates it offline. None of these steps needs a running Zone. When you need to prove the publisher's identity, sign with `pikg sign`.
4. Test on a development Zone. For the first installation, run `buckyos app fetch <package> --plan <plan file>` to generate an install plan, then `buckyos app install <package> --plan <plan file>`. After that, change the code, bump the version number, repackage, and `buckyos app install <new package>` performs the upgrade. A package with the same version number but different content is rejected.
5. Hand it to users. Give users the `.pikg` file or its HTTP(S) address. Opening a `.pikg` in Desktop brings up the system's unified installation dialog, which shows the check results, the signer, the security level and the risk level, and the administrator confirms; the administrator can also install from the command line. `buckyos app publish` publishes the package to this Zone's repository (Repo).

   > **Planned (partly implemented):** The installing side can already resolve an app's catalog and check for updates by App DID (of the form `did:bns:<name>.<publisher>`); there is no command yet to publish a package to a place where other Zones can fetch it, or to update the BNS record. For now, distributing an app means distributing the `.pikg` file or a download address.

6. Use. Users open the app from Desktop, or go directly to its subdomain; Agents use it by following a skill.

## What to read next

- [Setting up the development environment](dev-environment.md): prepare a development Zone that can install apps, the CLI and the SDK.
- [App types: which one to build](app-types.md): a comparison of the six app types and how to choose.
- [BuckyOS Runtime](runtime.md): how an app gets its identity, logs in, and finds and calls system services.
- [Prefer TypeScript for development](typescript-first.md): installing the SDK and minimal examples.
- [BuckyOS overview](../doc/overview.md): BuckyOS from the point of view of system design.

## Implementation

- `src/kernel/node_daemon/src/app_loader.rs`: how apps run, the injected environment variables, the data directory
- `src/rootfs/etc/boot_gateway.yaml`: the gateway's forwarding by subdomain and `/kapi/<service name>`, the login check and redirect for apps
- `src/kernel/scheduler/`: the scheduler, which decides which node an app instance runs on and generates the gateway's app routes
- `src/kernel/verify_hub/`: login and session tokens
- `src/frame/control_panel/src/app_install_frontdoor.rs`: the installation front door: who can install, checking and committing
- `src/frame/control_panel/src/app_shelf.rs`: `app publish` to this Zone's Repo
- `src/frame/desktop/src/sysdlg/app_installer/`: the system's unified installation dialog
- `src/kernel/buckyos-api/src/permission.rs`: the permissions an app can declare
- `src/kernel/buckyos-api/src/pikg_trust.rs`: the package version rules, security level and risk level
- `src/frame/opendan/`, `src/frame/aicc/`, `src/frame/aiworkspace/`, `src/frame/msg_center/`: the Agent runtime, AICC, AiWorkspace, the message center
- buckyos-websdk `cli/modules/pikg.ts`, `cli/modules/app.ts`: the `buckyos pikg` and `buckyos app` commands

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [PIKG documentation overview](../design/pikg/README.md)
- [PIKG type registry](../design/pikg/types.md)
- [Third-party app development: from HTTP server to local DV testing](../design/sdk/app-dev-quickstart.md)
- [*BuckyOS Design and Implementation* (unfinished)](<../design/sdk/introduce/README.md>)
