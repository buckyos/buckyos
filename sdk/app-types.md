<!-- source: sdk/zh_CN/app-types.md blob: 59c72b7fc116b2a5ceefd63fe16953755de7b217 -->
# App types: which one to build

On BuckyOS, what a developer delivers is a `.pikg` package (BuckyOS's package format). The package's type decides where it is installed, who runs it, and which system capabilities it can use. This article is for developers getting ready to write their first app: it first compares six common forms of development in one table, then gives advice on choosing, then goes through each form one by one: what it is good for, where it runs, what it can use, and which commands develop and package it. Each section ends with a link to a detailed article.

## Comparison

| Form | Good for | Where it runs | Package type (`app_type`) and subpackages | `pikg init --kind` | Installed to |
| --- | --- | --- | --- | --- | --- |
| AiWorkspace extension | Adding controls and templates to workspaces, used by people and Agents together | The AiWorkspace page in the browser | `aiws`, subpackage `aiws` | `aiws-controls` | The installer's AiWorkspace library |
| Static web app | Frontend-only tools and pages | The browser; the gateway serves the files directly | `web`, subpackage `web` | `static-web` | The user's app instance, with its own subdomain |
| Script host app | Needs some backend logic, written in TypeScript | The script runtime provided by the system | `dapp`, subpackage `script` | `script` | Same as above |
| Porting an existing app | An existing server program or Docker image | A Docker container on a node | `dapp`, subpackages `amd64_docker_image` / `aarch64_docker_image` | `docker` | Same as above |
| Self-host group extension | Adding panels and rules to groups hosted by your own Zone | An app on the group owner's Zone, plus the group's configuration | Not a separate type; uses `web` or `dapp` | According to the form of the app itself | The app is installed as usual, then written into the group configuration |
| Skills | Teaching an Agent to do a kind of task | Does not run; read by the Agent | `agent_skills`, subpackage `agent_skills` | `agent-skills` | A single Agent |

A few notes:

- `web` and `dapp` are "App-class": installing one creates an app instance (AppInstance) for a user, which the scheduler places and node-daemon starts, and each instance has its own subdomain. `aiws` and `agent_skills` create no app instance; they are installed into the AiWorkspace library and into an Agent, respectively.
- Who can install: the Zone administrator, who must enter the password again (sudo) when installing in Desktop or with a control panel session; or the administrator's read-write Agent on the owner's behalf, provided the package's risk level is not "High". A Skills package can only be installed into an Agent whose owner is an administrator, by the owner or the owner's read-write Agent. Read-only Agents cannot install.
- The risk level is determined by the package's content category and signature. A package that runs code on a node (`dapp`) is "High" when unsigned; an `aiws` package with only declarative content is "Low" whatever its signature. The installation dialog shows the security level and the risk level.

## How to choose

Go down the list by "the least you need":

1. You only want an Agent to learn to do something, and the commands or interfaces it needs already exist: write Skills. It often comes with other forms: you build an app, then add a skill that teaches Agents to use it.
2. What you are building is content such as tables, cards or boards that lives in a workspace and that people and Agents edit together: write an AiWorkspace extension. The data is stored in the workspace, and you need no backend of your own.
3. You only need a frontend, and the data can live in system services: build a static web app. It has no server process, costs the least to install and run, and can be installed even on BuckyOS editions without a container runtime.
4. You need your own server-side logic, for example receiving callbacks, scheduled processing or keeping your own state: build a script host app, written in TypeScript. The system prepares the runtime environment, and you do not need to build an image.
5. You already have a server program, or depend on a particular language or system library: package it as a Docker image and port it. It can only run on nodes with a container runtime.
6. The feature is about groups, for example adding a panel to a group, or checking before someone joins or posts: build a self-host group extension. Underneath, it is still an app of type 3, 4 or 5.

If you are unsure, start with a static web app or a script host app: both use TypeScript and the same SDK, and the code of the web part can be shared.

## The common development flow

All forms are packaged in roughly the same way (AiWorkspace extensions are exported from a workspace for packaging, and Skills has an extra check command; see their sections). In the project root:

```bash
npm install buckyos                       # The SDK and the buckyos command are in the same npm package
npx buckyos pikg init . --kind script --owner did:bns:alice --source ./app
npx buckyos pikg doctor                   # Check the metadata and the source directory
npx buckyos pikg build                    # Generate dapp_dist/: the AppDoc and each subpackage
npx buckyos pikg pack                     # Produce dapp_dist/<name>-<version>.pikg
npx buckyos pikg info dapp_dist/<name>-<version>.pikg   # Validate the package offline
```

`pikg init` writes two files: `dapp_meta/app.json` (the app metadata, which becomes the AppDoc) and `dapp_meta/pikg.json` (where the subpackages come from). For types such as AiWorkspace extensions and Skills, it also writes a skeleton when the source directory does not exist yet. Commit `dapp_meta/` to version control; `dapp_dist/` is regenerated on each build. The app's identifiers are derived from `--owner` and the name: with name `notes` and owner `did:bns:alice`, the App DID is `did:bns:notes.alice` and the AppId is `notes.alice.bns.did`. When you need to prove the publisher's identity, sign with `pikg sign`. None of the steps above needs a running Zone.

The installation command depends on the type:

| Type | Command-line installation |
| --- | --- |
| `web`, `dapp` | First time: `buckyos app fetch <package> --plan <plan file>`, then `buckyos app install <package> --plan <plan file>`; after that, `buckyos app install <new package>` performs the upgrade |
| `aiws` | `buckyos app install <package>`, installed into the installer's control library |
| `agent_skills` | `buckyos skill install <package> --agent <AgentId>` |

These commands print the check results and ask for confirmation before running; in a script, add the global option `--yes` (as in `buckyos --yes app install …`). Opening any `.pikg` in Desktop brings up the system's unified installation dialog, which goes to the confirmation page for the package's type. `buckyos app install` rejects `agent_skills` packages (`SKILLS_NOT_AN_APP`); use `buckyos skill install` for them.

## AiWorkspace extensions

AiWorkspace (AI workspace) is a structured workspace that people and Agents edit together, made of canvases, data tables, rich text and more. An extension package adds controls and templates to it.

Good for: ways of displaying and editing a particular kind of data, such as KPI cards, boards or forms in a specific format; or a whole set of workspace templates. Once a control is built, people insert it on a canvas, and Agents can also place it on a canvas with `buckyos aiws place` and read and write the data it is bound to with the `aiws` commands.

Where it runs: there are three kinds of controls.

- `declarative`: a JSON declaration, interpreted by the host, with no code.
- `composite`: combines existing controls into one panel, with no code.
- `html`: your own HTML and scripts. It runs in a same-origin iframe inside the AiWorkspace page, and reads and writes the workspace through the `window.aiws` interface provided by the host. The iframe only isolates styles and crashes; it is not a security boundary. So packages with `html` controls are assessed for risk as "running code in a restricted environment".

What it can use: the workspace's data (tables, rich text, files and media), bindings and events, as well as the workspace's permissions, locks and undo. All writes go through the workspace service. The package has no server process of its own.

Installed to: each user has an AiWorkspace library, and an Agent uses its owner's library. A whole package is limited to 256 MiB. Once a control is brought from the library into a workspace, that workspace holds its own copy of the definition. After the package in the library is upgraded, the definitions already brought into a workspace are upgraded with `buckyos aiws ext-upgrade`; the settings and content of existing instances are kept.

Development and packaging:

```bash
npx buckyos pikg init . --kind aiws-controls --owner did:bns:alice --source ./aiws   # Generate a skeleton declarative control; add --composite for a composite control
npx buckyos aiws build ./aiws/controls/<control directory> --workspace <ws_id>   # Build into a workspace; instances on canvases update immediately
npx buckyos aiws ext-export <definition id> --workspace <ws_id> --out ./pack --name <name> --version <version> --owner did:bns:alice --pikg
```

During development, build the control into your own workspace first, and build again after changing the source; `--watch` only works for source directories in the Zone, not for local directories. Packaging is done by exporting from the workspace: `ext-export --pikg` packs the version built in the workspace, together with its dependencies, into a `.pikg`. The generic `pikg build` and `pikg pack` only check the control digests, and only work for a skeleton generated by `pikg init` that has not been touched, or for a bundle exported by `ext-export`; once you have built in the source directory (which leaves `.aiws-build.json` there) or changed the source, they fail.

The package is installed by the Zone administrator, with `buckyos app install` from the table above; `buckyos aiws library install` can also install it, but only accepts a session the administrator obtained by logging in from the command line. To reuse controls only among your own workspaces, add `--install` when exporting to save them straight into your own control library, with no administrator needed.

See [AiWorkspace extensions](app-aiws-extension.md).

## Static web apps

An app with only frontend files (HTML, JavaScript, CSS, images) and no backend process.

Good for: tool pages, editors, viewers, and frontend apps that keep their data in system services.

Where it runs: the user's browser. After installation, node-daemon unpacks the files on the node, and the gateway serves them directly under the app's subdomain. When the app does not allow guests, the gateway checks login before the request reaches it, and users who are not logged in are first taken to the Zone's login page. Editions without a container runtime also support this kind of app.

What it can use: the page logs in with the SDK (redirecting to the Zone's login page, then back to the app), then calls system services. System services are mounted under `/kapi/<service name>`, on the same origin as the page, so there is no cross-origin handling to do. Services check permissions by "which app, which user"; if you need user data, declare it in `permissions` in `app.json`.

Development and packaging:

```bash
npm run build                                 # Build to ./web/dist with the frontend tools you like
npx buckyos pikg init . --kind static-web --owner did:bns:alice --source ./web/dist
npx buckyos pikg build && npx buckyos pikg pack
```

See [Static web apps](app-static-web.md).

## Script host apps

You deliver TypeScript (or Python) source code; the system provides the runtime, starts the process, and restarts it after it exits.

Good for: apps that need server-side logic but are not worth maintaining an image for, such as handling forms, receiving callbacks from external services, or organizing data on a schedule.

Where it runs: decided by the node, not chosen by the developer.

- The node has a container runtime (the usual case): the app runs in the system's Worker image, one container per app instance. TypeScript and JavaScript run on Deno, and Python is also supported.
- The node has no container runtime, for example BuckyOS Desktop Lite (product edition `lite`): the app runs directly on the node's own Deno, only TypeScript and JavaScript are supported, and the process's permissions are narrowed to the app's own directories. Apart from the script host apps preinstalled with the product, the Lite edition only accepts the user's own script host apps (where the AppDoc's owner is the user it is installed for).

So use a `.ts` entry, and the app runs on both kinds of node.

What it can use: its own process and port (it listens on the port given by the environment variable `BUCKYOS_SERVICE_PORT`), a data directory `BUCKYOS_DATA_DIR` that is kept across versions, and the identity `BUCKYOS_APP_TOKEN` injected by node-daemon: the SDK uses it to obtain a session from verify-hub, then calls system services through the gateway of its node. The external entry point is the app's subdomain, declared in `service_config_tips.service_endpoints` in `app.json`.

Development and packaging:

```bash
npx buckyos pikg init . --kind script --owner did:bns:alice --source ./app
# Declare service_endpoints in dapp_meta/app.json (the generated one is empty), then:
npx buckyos pikg build && npx buckyos pikg pack
```

See [Script host apps](app-script-host.md).

## Porting an existing app

Turn an existing server program into a Docker image and pack it into a `.pikg`.

Good for: open-source projects or in-house services that already have a mature server; programs written in Go, Rust, Java and other languages; programs that depend on particular system libraries.

Where it runs: a Docker container on a node. The package carries images per architecture: `amd64_docker_image` (x86_64) or `aarch64_docker_image` (ARM64), or both. It can only be installed on nodes with a container runtime; editions without a container runtime reject this kind of app.

What it can use: the container has environment variables such as `BUCKYOS_APP_TOKEN`, `BUCKYOS_DATA_DIR` and `BUCKYOS_HOST_GATEWAY` (see [Runtime](runtime.md#environment-variable-protocol)), and the app's data directory is mounted into the container. Unlike script host apps, the container has no `BUCKYOS_SERVICE_PORT`: the program listens on the `inner_port` declared in `app.json`. The program can call system services with the SDK (Node.js), or send HTTP requests directly: kRPC, the RPC protocol between system services, is JSON over HTTP. Programs that do not call system services also run; they just cannot use the Zone's accounts and data.

Development and packaging:

```bash
docker build -t myapp:1.0 .
npx buckyos pikg init . --kind docker --owner did:bns:alice --source myapp:1.0   # Reads the architecture from the local image
npx buckyos pikg build && npx buckyos pikg pack                                    # The image is exported during build
```

See [Porting an existing app](app-port-existing.md).

## Self-host group extensions

A self-host group is a group hosted by the group owner's Zone. Apps can add business capabilities to such groups. This is not a separate package type: you write an ordinary app, install it on the group owner's Zone, then write it into the group configuration through the group interface of the message center (`msg-center`).

Good for: businesses such as customer support, communities and courses, combining the following as needed.

- Group configuration: write the templates, rules, announcement and limits all at once when creating the group (`group.create`), then modify them by revision (`group.apply_config`).
- Panels: show the app's page in an iframe in the group session details in MessageHub. The address must be https and under an app subdomain of the group owner's Zone; a group can have at most 8 panels.
- Business hooks: when someone joins, posts or reads messages, the group owner's Zone calls back the app's HTTP service, and the app decides whether to allow or deny. Requests are signed with HMAC-SHA256; on the Rust side they can be verified with `buckyos_api::verify_group_hook_signature`.
- Custom client: the app's own pages send and receive group messages with the `group.*` interfaces and `msg.post_send`, and the group can be restricted so that it is reachable only through the app.
- Customer sign-in: the app's backend issues login credentials for its own external customers and brings them into a given group session.

Where it runs: if you only use configuration and panels, a static web app is enough; if you use business hooks or customer sign-in, you need a server process, so use a script host app or a Docker app.

Development and packaging: package and install according to the app form you chose, then call the group interface to write the configuration. `test/test_msg_center/group_ext_sample/` in the repository has a minimal example for each kind of extension.

See [Self-host group extensions](app-self-host-group.md).

## Skills

A skill is a plain-text manual for an Agent to do a kind of task: a `SKILL.md`, plus an optional `references/` directory. The Agent reads it when needed and follows it.

Good for: teaching an Agent to use your app, a set of commands or a procedure. A skill itself carries no commands and no installation scripts: the commands it uses are either standard system commands or come from extension tool packages, and their names are listed in `commands` in the front matter.

Where it runs: it does not run. The package has three directories by purpose: `cmd_skills/` (used in daily work and in conversations), `plan_skills/` and `goal_skills/`, with one subdirectory per skill. Installation only checks and copies; nothing is executed. Packages with a `tools/` directory or non-UTF-8 files are rejected. Sessions that already exist keep using the manuals they were created with; only new sessions use a newly installed skill.

Installed to: a single Agent. A package is limited to 64 MiB.

Development and packaging:

```bash
npx buckyos pikg init . --kind agent-skills --owner did:bns:alice --source ./skills   # Generates skills/cmd_skills/<name>/SKILL.md
npx buckyos pikg build && npx buckyos pikg pack
npx buckyos skill install dapp_dist/<name>-<version>.pikg --agent <AgentId>
```

During development you can also install a directory directly: `buckyos skill install ./skills --agent <AgentId>`; only the Agent's owner can do this. Installation first lists the plan and then asks for confirmation; add `--yes` when running non-interactively.

See [Skills](app-skills.md).

## Other package types

The following are also `.pikg` types or types in the PIKG system, but they are not common starting points for third-party app development:

- Agent template (`agent`, `--kind agent`): the root file system template used to create an Agent, containing `agent.toml`, prompts, behaviors and skills, for example Jarvis, which is built into the system.
- Extension tools (`ext_tools`, `--kind ext-tools`): command-line tool packages installed on every node of the Zone, used by Agents and system services, imported and enabled with `buckyos ext-tools`.
- Local model (`model`, `--kind model`): one quantization variant of a model, installed as an App and bound to a node by the scheduler. It has no `.pikg`; the weights are on a download service and fetched by reference.

## Implementation

- buckyos-websdk `cli/modules/pikg.ts`: the `buckyos pikg` command, and the mapping from `--kind` to package type and subpackages
- buckyos-websdk `cli/modules/app.ts`: the `buckyos app` command, which branches by package type
- buckyos-websdk `cli/modules/aiws.ts`, `src/aiws_ext.ts`: the extension control commands of `buckyos aiws` and the packaging checks
- buckyos-websdk `cli/modules/skill.ts`: the `buckyos skill` command
- `src/kernel/buckyos-api/src/app_doc.rs`: AppDoc, `service_config_tips`, `service_endpoints`
- `src/kernel/buckyos-api/src/pikg_trust.rs`: version rules, security level, content category, risk level
- `src/kernel/buckyos-api/src/product.rs`, `src/product/`: product editions and admission rules (Lite edition)
- `src/kernel/scheduler/src/app.rs`: whether a script host app runs in a container or natively (`app_run_mode`)
- `src/kernel/scheduler/src/system_config_agent.rs`: gateway routes for static web apps (`build_static_web_app_host_entry`)
- `src/kernel/node_daemon/src/app_loader.rs`: how each kind of app runs, and the injected environment variables
- `publish/aios/entrypoint.sh`: entry selection and language detection for script host apps in the Worker image
- `src/frame/control_panel/src/app_install_frontdoor.rs`: the installation front door, who can install, sudo and command-line sessions
- `src/frame/desktop/src/sysdlg/app_installer/`: the system's unified installation dialog
- `src/frame/aiworkspace/`, `src/frame/desktop/src/app/aiworkspace/ui/extensions/htmlRuntime.ts`: AiWorkspace's extension library and the HTML control host
- `src/frame/msg_center/src/group_types.rs`: validation of group configuration, panels and business hook declarations
- `src/kernel/buckyos-api/src/group_hook.rs`: group hook signatures
- `test/test_msg_center/group_ext_sample/`: self-host group extension samples
- `src/frame/lib_opendan/src/skills.rs`: layout checks, install plans, installation and removal of skill packages
- `src/frame/opendan/src/skill_packages.rs`: how the Agent service reads skill packages from the Zone, installation permissions

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [PIKG type registry](../design/pikg/types.md)
- [PIKG container format](../design/pikg/format.md)
- [OpenDAN Agent development guide](../design/sdk/OpenDAN_Agent_Dev_Guide.md)
- [Third-party app development: from HTTP server to local DV testing](../design/sdk/app-dev-quickstart.md)
- [App package configuration](../design/sdk/app-package-config.md)
- [Extending the self-host group](../design/sdk/扩展self-host-group.md)
