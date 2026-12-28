<!-- source: sdk/zh_CN/dev-environment.md blob: ee1c03b7bcaff35e084698850d6fca86428ce6b2 -->
# Setting up the development environment

This article explains how to prepare a development environment for BuckyOS. It is written for two kinds of readers. The first are third-party app developers, who need a Zone that can install apps, the `buckyos` command-line tool and the SDK. The second are BuckyOS contributors, who build, install and run a development Zone from source. After reading it, you will know what to install on each platform, which command builds, starts, checks and stops the system, and which commands wipe configuration and data.

## Choose your path

BuckyOS apps are installed and run in a Zone. A Zone is a logical cloud owned by a user, made of a group of devices that belong to the same owner. The smallest Zone has only one device, which is also the OOD (Owner Online Device, the node that hosts core services such as system-config and the scheduler).

| What you want to do | What you need |
| --- | --- |
| Develop apps | A Zone where you have administrator rights; the `buckyos` CLI; the SDK (npm package `buckyos`) |
| Modify BuckyOS itself | The full build toolchain; a development Zone built and started from source |

You do not need to build BuckyOS from source just to develop apps. But porting a Docker app needs a Zone that can run containers, so keep this in mind when you choose a Zone.

## Prepare a Zone that can install apps

### BuckyOS Desktop

BuckyOS Desktop is a desktop app installed on a Mac or on Windows. It is itself a single-node Zone. Download the installer from the BuckyOS release page. After installing and activating it, open Desktop (web UI), the BuckyOS desktop in the browser, which is also the control panel. Go to "App Service › Add app" and choose a `.pikg` file under "Choose application package" to install an app; you can also drag the file in. Opening a `.pikg` file in "Files" also brings up the install dialog.

BuckyOS Desktop Lite does not run containers. It can only add static web apps and script host apps that you wrote yourself and that run with Deno. It does not support Docker apps, Python script host apps, or script host apps written by others.

### Development Zone from source

A Zone started from source on a Linux development machine is the best for debugging. When it is started with the `dev` config group, it needs no manual activation, and it has these presets:

| Item | Value |
| --- | --- |
| Zone domain | `test.buckyos.io` |
| Owner | `devtest` |
| Password | `bucky2025` |

Public DNS resolves both `test.buckyos.io` and `*.test.buckyos.io` to `127.0.0.1`. So in the development machine's browser you can open `http://test.buckyos.io` directly to reach the desktop, and installed apps can be reached at `http://<app name>.test.buckyos.io`, without editing hosts. When the Zone runs in a virtual machine, access it from inside the virtual machine, or set up name resolution and forwarding on the host yourself.

For the setup steps, see "Building BuckyOS from source" below.

### An existing Zone

Any Zone where you have administrator rights can be used for testing, because only Zone administrators can install apps. Do not debug on a Zone you use every day: packages at the development stage are not signed, and their security level at install time is "Not signed (development)".

## Install the CLI and SDK

The `buckyos` CLI and the TypeScript SDK are in the same npm package, `buckyos`. The CLI initializes app projects, builds and packs PIKG packages (the BuckyOS package format, `.pikg` files), and installs and manages apps. The SDK is the library you `import` in app code.

Install it in your app project:

```bash
npm install buckyos
npx buckyos --version
```

This step requires Node.js 22.13 or later. A node with BuckyOS installed also has a CLI that ships with the system, at `$BUCKYOS_ROOT/bin/buckyos` (by default `/opt/buckyos/bin/buckyos`). It carries its own Deno runtime and does not depend on Node.js. Its version follows the system and may lag slightly behind the latest version on npm.

The CLI's commands are organized in modules; `buckyos --help` lists all of them. These are the ones used most when developing apps:

| Module | Purpose |
| --- | --- |
| `pikg` | `init` generates the package configuration, `doctor` checks the environment and the configuration, `build` and `pack` build the package, `info` inspects a package, `sign` signs it |
| `app` | App lifecycle: `fetch`, `install`, `status`, `list`, `uninstall`, `rollback` and others |
| `auth` | `whoami` shows the current identity |
| `config` | Manages profiles, that is, which Zone to connect to and with which protocol |
| `task` | `task wait <id>` keeps waiting for a background task |

Output is JSON by default; add `--output table` or `--output text` to get a format that is easier to read. The default timeout is 30 seconds; for slow operations such as installing a Docker app, add `--timeout 10m`. Global options such as `--profile`, `--output`, `--timeout` and `--input` must come before the module name. Put after the command, they cause `UNKNOWN_OPTION`.

### Connecting the CLI to a Zone

The CLI needs to know which Zone to connect to and as whom. The Zone is written in a profile. Profile files are in `~/.buckyos_tool/profiles/`; the environment variable `BUCKYOS_TOOL_CONFIG_DIR` changes the directory. `config set --profile-name` does not create a profile file, so create an empty one first:

```bash
mkdir -p ~/.buckyos_tool/profiles
[ -f ~/.buckyos_tool/profiles/dv.json ] || echo '{"schema_version":1}' > ~/.buckyos_tool/profiles/dv.json
npx buckyos config set zone --value test.buckyos.io --profile-name dv
npx buckyos config set default_protocol --value http:// --profile-name dv
```

By default the CLI connects to the Zone over HTTPS. The certificate of the development Zone built from source is issued by a test CA that the system does not trust, so set the default protocol to `http://`. Otherwise requests fail with `SERVICE_UNAVAILABLE`.

The identity is chosen in the following order; the first one found is used:

1. The command-line option `--session-token`;
2. The environment variable `BUCKYOS_APPCLIENT_SESSION_TOKEN`;
3. The command-line option `--session-token-file`;
4. The identity file given by `--identity` or in the profile;
5. An identity file found on the machine: a user identity under `~/.buckyos`, or, when running on a node, the node's own device identity. A device identity must be confirmed in the terminal; when running non-interactively, add `--yes`. This suits read-only queries;
6. When the Zone has developer mode turned on, the developer identity under `~/.buckycli`;
7. Interactive password login, which gives an ordinary control panel session.

When none of the first six applies and the command runs non-interactively, it returns `AUTH_REQUIRED`.

Note that item 2 comes before item 3: when `BUCKYOS_APPCLIENT_SESSION_TOKEN` is set, `--session-token-file` has no effect.

### Logging in with a private key

On your own development machine, logging in with a private key is recommended. The private key is stored under the current user's home directory. `<DID directory name>` is derived from the DID: for example, `did:bns:alice` becomes `alice.bns.did`, and `did:web:example.com` becomes `example.com`:

```text
~/.buckyos/local/identity/<DID directory name>/did.json
~/.buckyos/security/<DID directory name>/authentication.private.pem
```

- In `did.json`, `id` is your DID and `name` is your username in the Zone; both are required.
- The private key is an Ed25519 key in PKCS#8 PEM format and must match the public key registered in the Zone. Make it readable only by yourself: `chmod 700 ~/.buckyos/security`, and `chmod 600` on the private key file.
- The private key only signs on this machine. What is sent to the Zone is a login assertion that is valid for 60 seconds and can be used only once. Do not copy the private key to a shared server, an OOD or CI.
- Keep this machine's clock accurate. If it runs more than two minutes behind the Zone, the login assertion has already expired when it arrives and the login is refused.

```bash
npx buckyos --profile dv --identity alice auth whoami
```

It should show `principal_kind` as `user`, `appid` as `buckycli` and `auth_method` as `assertion`. A session obtained this way lasts only 180 seconds and cannot be refreshed. The CLI logs in again with the same private key before it expires, so long-running commands and the `--cli` interactive mode are not affected. If logging in again fails, the command ends right there; it does not switch to another account.

An administrator logged in with a private key is not asked for a password when installing. The following two things can also be done only with this kind of session; a password session cannot do them even with sudo:

- `--policy` (for example `--policy local-developer`, which replaces the same version with new content during development);
- `aiws library install` (which installs an aiws package directly into your own library).

### Logging in with a password

Without a private key, the CLI asks for a username and password. Viewing, checking before an install and everyday operations need no further confirmation. For operations that require sudo, such as installing, upgrading and uninstalling, the CLI asks for the password once more when it submits, and that confirmation is valid only for that one submission. You can install local packages and aiws packages without a private key; just use the ordinary install command:

```bash
npx buckyos --profile dv app fetch ./hello.pikg --plan ./hello.json
npx buckyos --profile dv app install ./hello.pikg --plan ./hello.json
```

Each command logs in separately. To run several in a row, use `npx buckyos --profile dv --cli` to enter interactive mode: you log in only once, but every install still needs the password.

A device identity selected automatically on a node can view and check, but cannot install: the `blockers` in the check result include `session_not_allowed`. A device has no password, so switch to your own user identity.

### Using a password in a script

A script cannot enter a password interactively, and `--yes` does not replace the password: when a password session runs non-interactively and reaches an operation that requires sudo, it returns `SUDO_REQUIRED`. On the development Zone built from source, you can use the preset administrator's password to get a control panel sudo session token from verify-hub (the service for unified login and session token issuance), save it to a file and give the file to the CLI:

```bash
node --input-type=module <<'JS'
import { writeFileSync } from 'node:fs';
import { buckyos } from 'buckyos/node';
const nonce = Date.now();
const rpc = new buckyos.kRPCClient('http://test.buckyos.io/kapi/verify-hub', null, nonce);
const { session_token } = await rpc.call('sudo_by_password', {
  username: 'devtest', password: buckyos.hashPassword('devtest', 'bucky2025', nonce),
  target: { kind: 'system', service_id: 'control-panel' }, login_nonce: nonce,
  expires_in_secs: 1800,
});
if (!session_token) throw new Error('login failed');
writeFileSync('.dv-session-token', session_token, { mode: 0o600 });
JS
npx buckyos --profile dv --session-token-file ./.dv-session-token auth whoami
```

`auth whoami` only parses the token locally. It should return `principal` as `devtest` and `appid` as `control-panel`. `expires_in_secs` is the token's validity period, at most 1800 seconds (30 minutes); without it, the period is 3 minutes. A sudo session token cannot be refreshed; when it expires, run the snippet above again. Add `.dv-session-token` to `.gitignore`. This approach suits only a local development Zone; do not use it on a Zone that holds real data.

This token is a control panel session, not a session logged in to with a private key, so it has some limits:

- `app install`, `app uninstall` and similar commands work;
- With `--policy`, the command is refused with `POLICY_NOT_ALLOWED`, so increase the version number when you test a new package;
- `aiws library install` is refused with `session_not_allowed`; use `app install` instead;
- After it expires, commands return `SESSION_EXPIRED`; the CLI does not get a new one for you.

Also, when running non-interactively (`--non-interactive`, or when the input is not a terminal), every operation that needs confirmation needs `--yes`: install, upgrade, rollback, uninstall, overwriting an existing install plan file, and using a device identity. Without it, the command returns `CONFIRMATION_REQUIRED`.

## Building BuckyOS from source

This section is for contributors who modify BuckyOS itself. It also suits app developers who want a complete development Zone on Linux.

### Get the source

Clone the following two repositories into the same parent directory:

```bash
git clone --branch main https://github.com/buckyos/buckyos.git
git clone --branch main https://github.com/buckyos/cyfs-gateway.git
```

cyfs-gateway is the BuckyOS gateway program. It lives in a separate repository and is built separately. If you need to modify the SDK or the CLI, also clone `buckyos-websdk` into the same parent directory. Without this directory, the build uses `buckyos@latest` published on npm.

### Dependencies

| Dependency | Used for |
| --- | --- |
| Rust (stable) | The kernel and system services |
| The C/C++ toolchain of the current platform, CMake | Native dependencies; libopus, used by AiWorkspace, is compiled from source |
| Python 3.12+, `uv` | Build and start scripts. `uv run` prepares `buckyos-devkit` automatically from `pyproject.toml` at the repository root, so you do not need to create a virtual environment by hand |
| Node.js, npm, pnpm | Web UIs and the SDK |
| Deno | The SDK/CLI distribution |
| Docker (on Windows, WSL containers can be used instead) | Running container apps |

The CI that builds BuckyOS uses Node.js 24, pnpm 10.13.1 and Deno 2.9.2. When you are not sure which versions to install, use these. The `package.json` of `buckyos-websdk` sets its own pnpm version in the `packageManager` field (currently 11.18.0); when you build the SDK from source, that version applies.

`devenv.py` at the repository root installs these dependencies for the current platform. First add `--dry-run` to see which commands it will run, then run it for real:

```bash
python3 devenv.py --dry-run
python3 devenv.py
```

It also accepts `--skip-docker` (do not install a container runtime), `--skip-cross-tools` (do not install the Linux cross-compilation tools), `--skip-buckyos-dir` (do not prepare `/opt/buckyos`) and `--skip-msvc` (do not install Visual Studio Build Tools on Windows).

Differences between platforms:

- Linux: installs build tools, CMake, OpenSSL, clang and unzip with the distribution's package manager (apt, dnf, yum, pacman or zypper); installs Node.js 24 if Node.js is missing (an existing version is left alone); installs rustup, uv and Deno, and tries to install Docker; enables pnpm through corepack; adds the musl cross-compilation target and toolchain; creates `/opt/buckyos` and makes the current user its owner. To run Docker without sudo, add yourself to the docker group and log in again.
- macOS: installs `git wget pkgconf cmake openssl@3 python@3.12 node pnpm rustup uv deno`, Docker Desktop and the musl cross-compilation tools with Homebrew, and prepares `/opt/buckyos`.
- Windows: installs Git, Python, Node.js LTS, pnpm, rustup, uv, Deno, CMake, Visual Studio 2022 Build Tools and LLVM with winget. Afterwards, check that Python is 3.12 or later. For the container runtime, it installs WSL by default and uses WSL containers; you can use Docker Desktop instead, see "Windows and WSL containers" below.

After `devenv.py` finishes, open a new terminal for the following steps. On Linux, uv and Deno are installed in the current user's home directory (`~/.local/bin`, `~/.deno/bin`). The installers add these two directories to the shell configuration files, but the `PATH` of the terminal that ran `devenv.py` does not change, and running the next step there fails with `uvx: command not found`. On Windows, the software installed by winget is likewise found only from a new terminal.

### Build and install cyfs-gateway

Starting from the root of the `buckyos` repository:

```bash
cd ../cyfs-gateway/src
uvx --from "buckyos-devkit @ git+https://github.com/buckyos/buckyos-devkit.git@main" buckyos-build
uvx --from "buckyos-devkit @ git+https://github.com/buckyos/buckyos-devkit.git@main" buckyos-install --app=cyfs-gateway
cd ../../buckyos/src
```

Building only the `buckyos` repository does not produce the gateway's executables, so this step is required the first time. Repeat it later when the gateway code is updated.

`--app=cyfs-gateway` installs only the gateway, into the runtime directory (`/opt/buckyos` by default). The gateway repository also contains `web3-gateway`, which the SN uses; without `--app` it is installed as well, into `/opt/web3-gateway`. A normal user cannot create directories under `/opt`, so the command ends with a `PermissionError`. A development Zone does not need it.

### Build BuckyOS

Run the following commands in `buckyos/src`:

```bash
uv run buckyos-build.py
```

`buckyos-build.py` first prepares the SDK/CLI distribution (which includes the Deno runtime), then calls `buckyos-build` from `buckyos-devkit`. When there is a sibling `buckyos-websdk` directory, it builds the SDK from source, and stops if that build fails, without falling back to the published package. Without that directory, it downloads `buckyos@latest` from npm. Do not run devkit's `buckyos-build` directly: that skips the distribution step, and `start.py` later refuses to start because it cannot find the distribution in `rootfs/libexec/buckyos-tool/`.

Build output is collected in `src/rootfs`. `buckyos-build.py` does not update the installed system; use `start.py` in the next step to copy the output into the runtime directory.

Common build options:

| Option | Effect |
| --- | --- |
| `--skip-web` | Skips the web modules; still prepares the SDK/CLI |
| `-s <module>...` | Builds only the given modules (several can be given); module names come from `src/bucky_project.yaml` |
| `amd64`, `aarch64` | Cross-builds for the Linux musl targets |

When the SDK source is elsewhere, give its location with the environment variable `BUCKYOS_SDK_TOOL_SOURCE`, and Deno with `BUCKYOS_SDK_TOOL_DENO`. Release builds use a prebuilt distribution; in that case the four variables `BUCKYOS_SDK_TOOL_ARTIFACT`, `BUCKYOS_SDK_TOOL_RELEASE_MANIFEST`, `BUCKYOS_SDK_TOOL_SBOM` and `BUCKYOS_SDK_TOOL_DENO` must all be set together.

### First start: fresh install

Agents and script host apps run in the worker image `paios/aios`, and BuckyOS does not pull it by itself. Pull it to this machine before the first start:

```bash
sudo docker pull paios/aios:latest-amd64     # latest-aarch64 on ARM64
```

On Linux, `node_daemon` runs as root, so pulling with `sudo docker` is enough; you do not need to add yourself to the docker group. On macOS, start Docker Desktop first and leave out `sudo`. The system also starts without this image, but the preinstalled script host app and the Agents you create later cannot be deployed, and `start.py` prints the missing image and the command that pulls it at the end. Skip this step when you install the Lite edition.

```bash
uv run start.py --all
uv run check.py --wait 60
```

A system that was just started needs ten seconds or more to bring up its services; `--wait 60` lets the check wait for up to 60 seconds.

`--all` is a fresh install, not a restart. Following `clean_paths` in `src/bucky_project.yaml`, it deletes `etc/`, `logs/`, `local/`, `security/`, `data/var/` and `data/cache/` under the runtime directory, copies all modules again, then generates the configuration with the `dev` config group. Identities, device configuration and logs are all rebuilt, with no backup. `etc/devenv.json` (local image overrides) is kept.

`data/` (including user files in `data/home/` and service data in `data/srv/`) and `storage/` are kept by default, and old data is carried into the new Zone.

To start from an empty Zone, use `uv run start.py --all --wipe-data`. `--wipe-data` can be used only together with `--all` or `--reinstall`. **It permanently deletes this machine's Zone data and migration backups**, and data migration is skipped for this start.

- It empties `data/`, `storage/`, the old `var/`, `cache/`, `tmp/`, `bin/applist.json`, `migrate-backups/` and `.node-updater/` under the runtime directory. The databases, WAL, objects and file chunks of the Named Store are all deleted. The installer restores the default `storage/named_store.json`, and new shards are created once the services start.
- In the container version, the app instance volumes that correspond to `storage/apps/<runtime_key>/` are deleted, including the safe-mode volumes. The shared tools volume and volumes with no corresponding directory are kept.
- It does not follow symbolic links to delete external files. A Named Store configured separately outside the directories above, and backups you exported elsewhere by hand, are not cleaned.

The runtime directory defaults to `/opt/buckyos` on macOS and Linux, and to `C:\buckyos` on Windows. The environment variable `BUCKYOS_ROOT` changes it.

`--all` installs the full edition by default. Add `--edition lite` to install the Lite edition: it runs no containers, can install only static web apps and your own Deno script host apps, and does not need Docker. Use the Lite edition on macOS and Windows development machines that have no container runtime.

To go through the real activation flow, use another config group:

```bash
uv run start.py --reinstall release
```

`--reinstall <config group>` is also a fresh install, but it does not keep `etc/devenv.json`. The command above generates a system that connects to the `buckyos.ai` environment and is not yet activated; open `http://127.0.0.1:3182` in a browser to activate it. The `nightly` config group connects to the `buckyos.io` environment. The other config groups (`vmtest`, `alice.ood1` and others) are for automated tests and are defined in `src/make_config.ts` and `src/devenv_config.ts`.

There is also a `build.py` at the repository root that chains all the steps above into one command: it checks and pulls the Docker images the system uses (`paios/aios` and others), clones the `cyfs-gateway` and `BuckyOSApp` repositories if they are missing, builds and installs BuckyOS and the gateway, runs `start.py --all`, and finally runs the checks. It too does a fresh install.

### Everyday updates and restarts

| Goal | Command (in `buckyos/src`) |
| --- | --- |
| Build | `uv run buckyos-build.py` |
| Install the latest build output and restart | `uv run start.py` |
| Restart only, without updating files | `uv run start.py --skip-update` |
| Check status | `uv run check.py` |
| Stop | `uv run stop.py` |

Without options, `start.py` first calls `stop.py` to stop the running system, then overwrites the installed modules with the build output, converts existing data to this version's format, and finally starts `node_daemon` (the process on each node that converges the machine to its target state). It does not build automatically, and it does not rebuild the configuration.

The conversion uses `node_updater migrate` from the installed package, and is skipped when the format is the same as at the last conversion. The originals of the converted databases stay in `migrate-backups/<time>/` under the runtime directory, and are removed only when `--wipe-data` is given explicitly. When data cannot be converted it is left as it is, and `start.py` prints the reason and exits without starting the system. Add `--skip-migrate` to skip the conversion and start directly; services may then refuse to read data in the old format.

The way it starts differs by platform:

- Linux: files are updated as the current user; wiping data, running `node_updater migrate` and starting `node_daemon` are done as root through `sudo`. Without `--wipe-data`, a reinstall keeps the owner of `.node-updater/` and `migrate-backups/`. `.node-updater/` must belong to root or to the owner of the runtime directory, otherwise the migration program refuses to start. The current user needs write access to the runtime directory and sudo rights. Do not wrap the whole script in `sudo`, or files owned by root will be left in the repository.
- macOS: in a graphical session, `start.py` registers and starts the LaunchAgent `com.buckyos.runtime` for the current user. In a sudo or SSH session, it falls back to starting the processes directly, and desktop-related capabilities are then unavailable.
- Windows: run the same commands in PowerShell.

If BuckyOS on this machine is managed by systemd, stop it with `systemctl` before updating; `stop.py` does not turn off systemd's automatic restart. Use different machines or environments for source development and for BuckyOS Desktop testing; otherwise they compete for the same runtime directory and ports.

`start.py` does not pull system images such as `paios/aios` and `paios/exttool`. When they are missing, it only prints a `docker pull` hint.

### Check status

```bash
uv run check.py
```

You can also run `uv run src/check.py` from the repository root. It decides from `etc/node_identity.json` whether the node is activated, then checks processes and ports:

- Processes: `node_daemon`, `cyfs_gateway`, `system_config`, `scheduler`, `verify_hub`, `control_panel`, `workflow`;
- Ports: 80, 3180, 3200, 3300, 4020, 4070. When the node is not activated, it checks port 3182 of the activation page instead.

`Overall Status` at the start of the output gives the overall state. If any item fails (`FAIL`), the exit code is 1. `control_panel` or `workflow` not running, or ports 4020 or 4070 not reachable, count only as warnings. On Linux, when run as a normal user, it cannot see which ports the root processes hold, so the port column shows `WARN ... is reachable`, the overall status is `Running With Warnings`, and the exit code is 0. As long as the ports are reachable, this is normal.

Right after the system starts, not all services are up yet, and the check reports `Booting` or `Abnormal`. With `--wait <seconds>`, it checks again every 2 seconds as long as an item fails, until everything passes or the time is over, and prints only the last result.

Service logs are under `$BUCKYOS_ROOT/logs`.

### Stop

```bash
uv run stop.py
```

`stop.py` ends BuckyOS processes by process name and by the recorded process IDs, unloads the LaunchAgent on macOS (so it is not started again automatically), removes app containers whose names start with `buckyos-app-`, and stops `devtest-*` containers on platforms other than Windows. On Linux, when run as a normal user, it runs itself again through `sudo`. The Lite edition does not call Docker.

## Windows and WSL containers

On Windows, `node_daemon` can manage Linux containers directly through `wslc.exe`. It needs neither Docker Desktop nor a distribution or Docker Engine installed in WSL. App packages still use Docker images.

Requirements: Windows 11, hardware virtualization turned on, and a WSL that includes `wslc.exe` (2.9.3 or later). In an administrator PowerShell, run the following and restart when prompted:

```powershell
wsl --install --no-distribution
wsl --update
wsl --version
wslc version
wslc run --rm hello-world
```

When `wslc.exe` is found, it is preferred; it is looked for in `PATH` and at `%ProgramFiles%\WSL\wslc.exe`. When it is not found, Docker is used. You can choose explicitly in the same PowerShell that starts BuckyOS:

```powershell
$env:BUCKYOS_CONTAINER_RUNTIME = "wslc"   # or "docker"
uv run src/start.py --skip-update
```

`stop.py` reads the same variable. When using WSLC, note:

- WSLC's images, containers and volumes are tied to the Windows user that calls it and to its privilege level. `node_daemon`, image import and `stop.py` must run as the same user at the same administrator level; otherwise they cannot see each other's resources.
- Do not switch runtimes while containers are running; stop them with the original runtime first. The two runtimes keep their images and volumes separately.
- Containers reach the Windows host through `host.wslc.internal`; this name is written into the container's environment variable `BUCKYOS_HOST_GATEWAY`. By default WSLC binds container ports only to the Windows loopback address, and BuckyOS does not specify another address.
- Images based on Alpine (musl) cannot resolve `host.wslc.internal` in WSLC. Images based on glibc (such as Ubuntu) do not have this problem.

So far, these have been verified on WSLC: container start, status queries, image loading, path binding, named volume persistence and `stop.py` cleanup. A full Windows installation, Zone activation and Agent conversations have not yet been verified end to end. Please report any problems you run into.

## Implementation

- `devenv.py`: dependency installation script for each platform
- `build.py`: dependency checks, build, fresh install and checks in one command
- `pyproject.toml`: required Python version and the `buckyos-devkit` dependency
- `src/buckyos-build.py`: build entry point; prepares the SDK/CLI distribution first
- `src/tools/prepare_sdk_tool_distribution.py`: the SDK/CLI distribution; uses `buckyos@latest` when there is no local SDK source
- `.github/workflows/build-linux.yml`: Node.js, pnpm and Deno versions used by CI
- `src/buckyos-install.py`: calls devkit's install command
- `src/start.py`: stop, update, convert data, start; `--all`, `--reinstall`, `--wipe-data`, `--edition`, `--skip-migrate`
- `src/stop.py`: stops processes and app containers
- `src/check.py`: activation, process and port checks; `--wait`
- `src/bucky_project.yaml`: module mapping, `clean_paths`, `data_paths`
- `src/make_config.ts`, `src/devenv_config.ts`: config groups
- `src/product/full.json`, `src/product/lite.json`: capabilities of the full edition and the Lite edition
- `src/kernel/buckyos-api/src/product.rs`: the Lite edition's limits on app types (only your own Deno script host apps)
- `src/kernel/node_daemon/src/wslc.rs`: container runtime selection and the search for `wslc.exe`
- `src/kernel/node_daemon/src/app_loader.rs`: the host address under WSLC
- `src/frame/desktop/src/app/app-service/pages/InstallWizard.tsx`: the install wizard in Desktop
- `../buckyos-websdk/cli/core/auth.ts`: the CLI's identity selection order
- `../buckyos-websdk/cli/core/config.ts`: profiles, global options, default protocol and timeout
- `src/kernel/verify_hub/src/main.rs`: `sudo_by_password` and the validity period of sudo tokens
- `../cyfs-gateway/src/bucky_project.yaml`: the gateway's build and install configuration

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [Third-party app development: from HTTP server to local DV testing](../design/sdk/app-dev-quickstart.md)
- [Using WSL containers on Windows](../design/windows_wslc.md)
