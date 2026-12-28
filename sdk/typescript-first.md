<!-- source: sdk/zh_CN/typescript-first.md blob: b8650ec6e2ce4dc72031e22e4b4504d27b389cf2 -->
# Prefer TypeScript for development

BuckyOS apps can be developed in many languages: a Docker app can contain a program in any language, and most system services are written in Rust. But for third-party developers, we recommend TypeScript first. This article explains why, then gives minimal examples from installing the SDK to logging in and calling system services, and finally explains the differences between the browser and the server side, and when to use Rust. After reading it you can use the SDK to call the Zone's system services from web pages and script host apps.

## Why TypeScript

### The SDK and the command line are the same source

The npm package `buckyos` contains both the SDK and the `buckyos` command-line tool. The modules of the command line (`cli/modules/` in buckyos-websdk) are written with this very SDK, imported from `buckyos/node`. The `$BUCKYOS_ROOT/bin/buckyos` that comes with an installed system (`$BUCKYOS_ROOT` is the runtime directory, `/opt/buckyos/` by default) runs the same source, executed by the system's own Deno; when you use `npx buckyos` in a project, it is executed by Node.js.

This has two benefits:

- Anything the command line can do, your code can also do through the SDK; there are no internal interfaces reserved for the command line.
- The command line's source is a ready-made set of examples. To find out how an operation is called, read the source of the matching module, or use `buckyos command describe <module> <command>` to see its full JSON schema.

### The same code runs in the browser, Deno and Node.js

The SDK is built separately for each runtime environment: importing it in a browser gives the browser build, and importing it in Node.js or Deno gives the server build. At initialization, the SDK works out which runtime environment it is in, and chooses the login method and the addresses of system services accordingly (see "Runtime environments" below).

Everywhere in BuckyOS that needs to run TypeScript already has a runtime:

- Web pages, including static web apps and AiWorkspace HTML controls, run in the browser.
- Script host apps are run by Deno: on nodes with a container runtime, in the system's Worker image; on nodes without one, directly on the node's own Deno, in which case only TypeScript and JavaScript are supported.
- The command line and Agent tools are run by Deno.

So an app written in TypeScript can also run on BuckyOS editions without a container runtime, with no extra runtime environment to prepare.

### Agents can read it and build on it

The tools BuckyOS writes for Agents are, as a rule, also written in TypeScript on top of this SDK, and are distributed with the system as source:

- `$BUCKYOS_ROOT/libexec/buckyos-tool/` holds the TypeScript source of the command line and the build output of the SDK; the latter comes with type declarations and source maps that include the source. Agent containers mount these files read-only.
- `$BUCKYOS_ROOT/libexec/buckyos-agent/` holds tools dedicated to Agents, such as image generation and media processing, all TypeScript source run by Deno.

By reading this code, Agents learn how to call the system, and can combine it into new tools. If your app is also written in TypeScript with the same SDK, then when an Agent reads your code and writes skills or tools for your app, it is dealing with the same set of interfaces.

### xllm has a TypeScript runtime

xllm is BuckyOS's layer for calling LLMs and building their context. `buckyos/xllm` in the SDK is its TypeScript implementation: a web page can run an Agent loop with tools in its own page, where the tools are JavaScript functions in the page and model calls go through the Zone's AICC (AI Compute Center, the Zone's unified AI entry point), using the current user's session. The TypeScript and Rust versions use the same run record format, and a shared set of test vectors keeps their behavior consistent; the Deno host provided by `buckyos/xllm/deno` can continue running tasks left by the Rust version.

The core only uses Web standard APIs such as `fetch`, `AbortController` and `TextEncoder`, so the same code runs in pages, Web Workers, Node.js and Deno.

## Getting started

### Installation

```bash
npm install buckyos
```

The current version is 0.7.x and requires Node.js 22.13 or later. The SDK changes quickly; pin the version with a lock file such as `package-lock.json`. No global installation is needed: `npx buckyos --help` uses the command line in your project.

In Deno, import with an npm specifier, for example in `deno.json`:

```json
{
  "imports": {
    "buckyos/node": "npm:buckyos@^0.7/node"
  }
}
```

A script host app may not have network access when it starts, so it is best to ship the SDK with the package: copy the SDK's build output into the package and point the import map at the files in the package; see [Script host apps: Bundle dependencies with the package](app-script-host.md#bundle-dependencies-with-the-package).

### Import paths

| Import path | Purpose |
| --- | --- |
| `buckyos` | Chosen automatically by environment: the browser build in a browser, the server build in Node.js and Deno |
| `buckyos/browser` | Explicitly use the browser build |
| `buckyos/node` | Explicitly use the server build (Node.js, Deno) |
| `buckyos/xllm` | The TypeScript runtime of xllm |
| `buckyos/xllm/deno` | The Deno host of xllm; not included in browser bundles |
| `buckyos/aiws_ext` | Checking and packaging AiWorkspace extension controls |
| `buckyos/app-frame` | Messages between an app page and the host that contains it (a Desktop window, the mobile client), such as the title bar and system dialogs |
| `buckyos/open-app` | Requests to open an app, and the rules for opening a new window or switching to one already open |

For the other import paths (`buckyos/nfsp`, `buckyos/content`, `buckyos/transfer`, `buckyos/provision` and so on), see `doc/modules/` in the SDK repository.

### Minimal example: web page

Below is the entry of a static web app. When not logged in, it goes to the Zone's login page; once logged in, it reads the current user and the user's preferences:

```ts
import { buckyos } from 'buckyos/browser'

// The app's AppId: App DID did:bns:notes.alice is written as notes.alice.bns.did
const APP_ID = 'notes.alice.bns.did'

async function start(): Promise<void> {
  await buckyos.initBuckyOS(APP_ID)

  const account = await buckyos.getAccountInfo()
  if (!account) {
    // The current window goes to the Zone's login page; after a successful login it comes back here and the page reloads
    await buckyos.loginByBrowserSSO()
    return
  }

  // The user's theme, language and public profile, provided by the control-panel service
  const prefs = await buckyos.getUserPreferences()
  document.body.textContent = `${account.user_id} · ${prefs.locale ?? ''} · ${prefs.theme ?? ''}`
}

void start()
```

A few notes:

- The argument of `initBuckyOS` is the app's AppId, which must match the installed app. The session cookie is issued per app instance, and the gateway and system services use it to decide "which app, which user".
- The login page is at `sys.<Zone domain>/login`. The app does not need its own login screen, and never sees the user's password.
- System services are mounted under `/kapi/<service name>`, on the same origin as the page, so calls from the browser involve no cross-origin requests.

### Calling any system service

The SDK provides typed clients for commonly used system services, such as `getAiccClient()`, `getAiWorkspaceClient()`, `getMsgCenterClient()`, `getTaskManagerClient()` and `getSystemConfigClient()`. For methods without a dedicated client, use the generic kRPC client:

```ts
import { buckyos } from 'buckyos/browser'

export async function readPreferences(): Promise<unknown> {
  const rpc = buckyos.getServiceRpcClient('control-panel')
  return await rpc.call('user.preferences.get', {})
}
```

kRPC is the RPC protocol between system services: an HTTP POST to `/kapi/<service name>` whose body is the JSON `{ "method": ..., "params": ..., "sys": [sequence number, session token] }`. The SDK fills in the sequence number and the session token; on the server side, the SDK also renews the session with verify-hub periodically. Languages without the SDK can send requests in this format directly.

### Minimal example: the server side of a script host app

The process of a script host app is started by node-daemon. The entry below logs in, then serves HTTP:

```ts
import { buckyos, RuntimeType, VerifyHubClient } from 'buckyos/node'

// node-daemon injects identity environment variables when it starts the process. BUCKYOS_APP_TOKEN is a login assertion;
// first exchange it with verify-hub on this node's gateway for this app instance's session token and refresh token
const env = (name: string) => Deno.env.get(name) ?? ''
const gateway = env('BUCKYOS_HOST_GATEWAY') || 'host.docker.internal'
const verifyHub = new VerifyHubClient(new buckyos.kRPCClient(`http://${gateway}:3180/kapi/verify-hub`))
const tokens = await verifyHub.loginByJwt({
  jwt: env('BUCKYOS_APP_TOKEN'),
  target: { kind: 'app', app_instance_id: env('BUCKYOS_APP_INSTANCE_ID') },
})
await buckyos.initBuckyOS('', {
  appId: '', zoneHost: '', defaultProtocol: 'https://', // The identity is read from environment variables
  runtimeType: RuntimeType.AppService,
  sessionToken: tokens.session_token,
  refreshToken: tokens.refresh_token,
})
await buckyos.login() // From here on the SDK renews automatically

const port = Number(env('BUCKYOS_SERVICE_PORT') || '3000')
Deno.serve({ port }, async () => {
  // This app instance's settings, stored in system-config at users/<owner>/apps/<AppId>/settings
  const settingsKey = `users/${env('BUCKYOS_OWNER_USER_ID')}/apps/${buckyos.getAppId()}/settings`
  await buckyos.getSystemConfigClient().set(settingsKey, JSON.stringify({ last_visit: new Date().toISOString() }))
  return Response.json({
    app: buckyos.getAppInstanceId(), // <AppId>@<owner>
    dataDir: buckyos.getAppDataDir(), // This app's persistent data directory, kept across versions
    lastVisit: await buckyos.getAppSetting('last_visit'),
  })
})
```

A few notes:

- When the current version of the SDK is initialized as `AppService`, you must pass in tokens that have already been exchanged. If you only call `initBuckyOS()` without tokens, the SDK checks `BUCKYOS_APP_TOKEN` as if it were a session token and reports `session token app_instance_id mismatch`.
- Before the settings have ever been written, both `getAppSetting` and `setAppSetting` fail because the key cannot be read (`setAppSetting` reads the existing settings first and merges), so the example writes the whole value with the system-config client.
- The port to listen on is given by `BUCKYOS_SERVICE_PORT`; do not hard-code it. For packaging and installation, see [Script host apps](app-script-host.md).

### Running an Agent loop in a web page

`buckyos/xllm` lets a page run an Agent loop with its own tools. The example below gives the model a single tool, and model calls go through AICC:

```ts
import { AiccLlmClient, MemoryRunStore, XllmRun, XllmTask, createSiteRuntime } from 'buckyos/xllm'
import { buckyos } from 'buckyos/browser'

let note = ''

// A scene: the model can only call the tools listed here
const runtime = createSiteRuntime({
  scene: 'notes.append',
  origin: location.origin,
  hostname: location.hostname,
  tools: {
    append_note: {
      spec: {
        description: 'Append text to the note',
        args_schema: { type: 'object', properties: { text: { type: 'string' } }, required: ['text'] },
      },
      call: ({ text }) => {
        note += String(text)
        return 'ok'
      },
    },
  },
})

export async function askAgent(input: string): Promise<string> {
  const deps = {
    llm: new AiccLlmClient(buckyos.getAiccClient()), // Uses the session of the currently logged-in user
    runtime,
    store: new MemoryRunStore(),
    hostPromptSections: 'NONE' as const,
  }
  const task = await XllmTask.prepareHosted(
    { model: 'llm.chat', max_tool_iterations: 4, tools: { enabled: true, tools: [{ name: 'append_note' }] } },
    'notes.append',
    'You help the user keep a note.',
    deps,
  )
  const run = await XllmRun.start(task, deps, { input })
  const outcome = await run.execute()
  return outcome.status
}
```

What the Agent in the page can do is capped by what the page's own JavaScript can do: it uses the page's session and has no extra permissions. The model's output is never executed as code.

## Runtime environments

The SDK determines the runtime environment at initialization: a browser page is `Browser` (`AppRuntime` inside the BuckyOS APP); in Node.js or Deno, it is `AppService` (an app process started by node-daemon) when the environment variable `BUCKYOS_APP_INSTANCE_ID` is set, and `AppClient` (a client outside the Zone, such as a command-line tool) otherwise. For the identity source, system service addresses and token renewal in each environment, see [BuckyOS Runtime](runtime.md#runtime-forms).

Differences to watch for when writing code:

- Meaningful only in the browser: `loginByBrowserSSO()` redirects to the login page; `getCurrentIdentity()` and `getUserPreferences()` depend on the browser session left by the login page, and return an anonymous identity or an empty result on the server side.
- Meaningful only in `AppService`: `getAppDataDir()`, which returns the `BUCKYOS_DATA_DIR` injected by node-daemon.
- An app's server side does not reach system services over the Internet; it goes to the NodeGateway of its node: `http://<BUCKYOS_HOST_GATEWAY>:3180/kapi/<service name>`.

`AppClient` is mainly for command-line tools; third-party apps rarely need it.

## When to use Rust

- System services and kernel components are written in Rust, using this repository's `buckyos-api` crate (`src/kernel/buckyos-api/`). Its runtime types correspond to those of the TypeScript SDK (`AppClient`, `AppService`, and `KernelService` and others used by system services).
- Runtime layers such as xllm keep a Rust implementation, and the TypeScript version stays protocol-compatible with it.
- When a third-party app needs Rust (or another language), package it as a Docker image; see [Porting an existing app](app-port-existing.md). The container also has environment variables such as `BUCKYOS_APP_TOKEN`, and the program can call system services directly in the kRPC format above. Script host apps only support TypeScript and JavaScript, plus Python in container mode.

Otherwise, prefer TypeScript: it runs on every form of BuckyOS, its SDK is the most complete, and it is the easiest for Agents to read and reuse.

## Implementation

- buckyos-websdk `package.json`: the npm package name, version, export paths, and the required Node.js version
- buckyos-websdk `src/sdk_core.ts`: the `buckyos` object, choice of login method, app settings, user preferences
- buckyos-websdk `src/runtime.ts`: detection of the runtime environment, service addresses in each environment, checking and renewal of session tokens
- buckyos-websdk `src/krpc_client.ts`: the kRPC client
- buckyos-websdk `src/verify-hub-client.ts`: `VerifyHubClient`, exchanging tokens with `loginByJwt`
- buckyos-websdk `src/browser.ts`, `src/node.ts`, `src/index.ts`: entry points of the browser and server builds
- buckyos-websdk `src/xllm/`: the TypeScript runtime of xllm; `tests/deno/`: interoperability tests between the Deno host and the Rust version
- buckyos-websdk `cli/`: the `buckyos` command line; `cli/modules/` holds the command modules, and `cli/system_launcher.ts` is the launch entry of the system-installed version
- `src/tools/buckyos-agent/`: TypeScript tools dedicated to Agents
- `src/kernel/node_daemon/src/app_loader.rs`: environment variables injected into app processes, and mounting the command line and SDK into Agent containers (`BUCKYOS_TOOL_MOUNT_ENTRIES`)
- `publish/aios/entrypoint.sh`: how script host apps run in the Worker image
- `src/kernel/buckyos-api/src/runtime.rs`: the runtime types on the Rust side
- `src/frame/llm_context/tests/vectors/`: the test vectors shared by the TypeScript and Rust versions of xllm
- "Tool implementation principles" in `AGENTS.md`: Agent tools are preferably written in TypeScript

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [The xllm TypeScript runtime](../design/llm_context/xllm_ts_runtime.md)
- [Third-party app development: from HTTP server to local DV testing](../design/sdk/app-dev-quickstart.md)
