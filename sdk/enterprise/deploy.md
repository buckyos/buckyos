<!-- source: sdk/zh_CN/enterprise/deploy.md blob: 9567182cbe0ce8b9e654a200ea05834be99faf16 -->
# Enterprise deployment guide

This article is for system integrators and administrators who deploy BuckyOS on Linux servers: what the server must provide, how to build BuckyOS from source and install, activate, upgrade and uninstall it, and where to start when something goes wrong. After reading it, you can turn a server into a Zone that people can sign in to and use. For the differences between the editions, see [BuckyOS Enterprise](README.md).

## Overview of the process

A server with BuckyOS installed has a single system service, `buckyos.service`, which runs `node_daemon`. node-daemon is the converging process on every node: it reads the configuration this node should have, and brings each system service and app to the target state. Programs and data are all under the runtime directory `/opt/buckyos/`. For what each subdirectory is for, see [Paths and ports](paths-and-ports.md).

Deployment has three steps:

1. Install. The program files go into `/opt/buckyos/`, and `buckyos.service` is registered and started.
2. Activate. While the node has no owner yet, node-daemon serves the activation page on port 3182. Activation binds an owner, an identity and a domain to this node, which then becomes the OOD (the node that hosts the core services) of a new Zone. After activation, port 3182 is closed.
3. Sign in and use it. The first boot takes about 2 minutes. Then open the Zone's domain in a browser and sign in with the owner's username and the password set during activation.

Today, a server becomes a Zone with a single OOD after activation.

## Server requirements

- Operating system: Linux with systemd.
- CPU architecture: x86_64 (`amd64`) or ARM64 (`aarch64`).
- Privileges: installing and running both need root; `node_daemon` runs as root.
- Containers: apps and Agents run in Docker containers. Docker must be installed on the server, with `docker.service` enabled.
- Disk: besides the data, leave room for the program files, the extension tools (`tools/`: ffmpeg, pandoc, python3 and others, shared by all Agents on the node) and the container images.
- Time: the system clock must be correct. Certificate checks use the node's time to decide whether a certificate is within its validity period.

### Network and access mode

The first step of the activation page is "Choose how this device is reached". It decides how the outside reaches this server:

| Access mode | Suited to | Ports to open to the Internet |
| --- | --- | --- |
| SN relay | Servers on an internal network with no public address | None; traffic is encrypted and forwarded by SN |
| Direct connection | Port forwarding is possible, or there is a public IPv6 address | Forward 443 and 2980; or forward only 2980, in which case browser traffic still goes through the SN relay |
| Fixed public IP | Cloud servers, VPS | 80, 443, 2980 |

SN (Super Node) is a helper node on the Internet that provides DDNS, certificate challenges and relaying for Zones. 2980 is the default rtcp port. rtcp is the BuckyOS tunnel protocol authenticated by device DIDs; devices and clients in the Zone use it to connect directly.

The server also needs Internet access: to download container images and extension tools, to connect to SN, and to request certificates from Let's Encrypt. If DNS is set to "DNS API", it also needs to reach the DNS provider's API and port 53 of the authoritative DNS. Do not open any port other than 80, 443 and 2980 to the Internet. For the full port table, see [Paths and ports](paths-and-ports.md).

## Installation

The public repository installs BuckyOS by building from source: build on a build machine, then install on the server over SSH. This also lets integrators review the source first and build with a toolchain they trust.

### 1. Build

Use a Linux build machine with the same architecture as the server, because the build output includes the build machine's Deno. Check out the three repositories `buckyos`, `cyfs-gateway` and `buckyos-websdk` into the same parent directory, and run `python3 devenv.py --skip-buckyos-dir` at the root of the `buckyos` repository to prepare the toolchain (`--skip-buckyos-dir` means the runtime directory is not created on the build machine). For the list of dependencies and the build options, see "Building BuckyOS from source" in [Setting up the development environment](../dev-environment.md). Then:

```bash
cd cyfs-gateway/src && uv run buckyos-build --app=cyfs-gateway amd64
cd ../../buckyos/src && uv run buckyos-build.py amd64
```

For ARM64, replace `amd64` with `aarch64`. The build output is under `src/rootfs/` in the two repositories.

### 2. Copy to the server

`deploy` is an SSH account on the server with passwordless sudo. Install `buckyos` first, then `cyfs-gateway`:

```bash
cd buckyos/src
uv run buckyos-install --app=buckyos --remote <server> --ssh-user deploy --sudo --target-rootfs /opt/buckyos
cd ../../cyfs-gateway/src
uv run buckyos-install --app=cyfs-gateway --remote <server> --ssh-user deploy --sudo --target-rootfs /opt/buckyos
```

When the target directory does not exist or is empty, `buckyos-install` performs a fresh install: it copies the program files and initializes the data directories. When the directory already holds an installation, it only overwrites the program files. It does not register the system service, does not start or activate anything, does not check app compatibility, and does not migrate data. Do not add `--all` or `reinstall`: they clean up and initialize again, deleting the identity, the configuration and the runtime data.

### 3. Network configuration

Generate the network configuration under `buckyos/src` on the build machine:

```bash
deno run -A make_config.ts release --rootfs /tmp/buckyos-init
```

Copy the generated `etc/machine.json`, `etc/product.json` and `bin/node-active/active_config.json` to the same places under `/opt/buckyos/` on the server. `release` means the `buckyos.ai` network, and `nightly` means the `buckyos.io` network. A backup can only be restored to a node on the same network, so the servers of one organization should use the same configuration.

### 4. Container images

node-daemon does not pull images by itself. On the server, pull the images for the app and Agent runtime environment and for the extension tools. For ARM64, replace `amd64` with `aarch64`:

```bash
sudo docker pull paios/aios:latest-amd64
sudo docker pull paios/exttool:latest-amd64
```

Without these two images, the system services run as usual, but Agents and script host apps cannot be deployed.

### 5. System service

On the server, create `/etc/systemd/system/buckyos.service`:

```ini
[Unit]
Description=buckyos node daemon
After=network.target

[Service]
ExecStart=/opt/buckyos/bin/node-daemon/node_daemon --enable_active
User=root
WorkingDirectory=/opt/buckyos/bin
Restart=always

[Install]
WantedBy=multi-user.target
```

Do not change `Restart=always` to `on-failure`: after activation completes, node-daemon exits normally and relies on systemd to start it again in running mode. Then:

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now buckyos.service
```

### Building a system package

To distribute BuckyOS as a system package, run `make_local_pkg.py build-pkg` at the repository root on the build machine to build a `.deb` (add `--format rpm` for an `.rpm`). The file name looks like `buckyos-linux-amd64-<version>.deb`. The package's install script creates the `buckyos.service` above and starts it; on upgrade, it first checks app compatibility, then migrates the data. The package does not include the network configuration: after installing, put it in place as in step 3, then restart the service. On removal, the `.deb` has no removal script: `apt remove` only deletes the files in the package, and `buckyos.service` stays enabled. The `.rpm` disables the service on removal, but the unit file stays where it is. In both cases, clean up by hand as described in "Uninstallation".

### Using the official installer

Official Linux releases of BuckyOS come with an installer script, `linux.sh`. If you have it, run it as root to do all the steps above: it installs the dependencies and Docker with `apt` or `yum`, downloads and verifies the package, copies the files, writes the same `buckyos.service` and starts it, and on success tells you to open `http://127.0.0.1:3182/index.html`. Common options:

| Option | Effect |
| --- | --- |
| `--tag latest\|stable\|nightly` | Choose the release channel; default `latest` |
| `--version <version>` | Install a specific version |
| `--cluster release\|nightly` | Which network the node joins; default `release` for a new installation. A node that already has an identity cannot change network |
| `--silent` | Non-interactive: if, before upgrading, some app is found that cannot load on the new version, the upgrade is aborted |
| `--auto-update` | Upgrade only if BuckyOS is already installed and a newer version exists; otherwise do nothing |

## Activation

### Opening the activation page

The activation page listens on `0.0.0.0:3182` and needs no sign-in: whoever opens it first can activate the node under their own name. So do not open port 3182 to the Internet.

- Server on a LAN: on a computer in the same network, open `http://<server address>:3182/`.
- Cloud server: create an SSH tunnel on your own computer, keep that terminal open, then open `http://127.0.0.1:3182/`:

  ```bash
  ssh -N -L 3182:127.0.0.1:3182 <user>@<server>
  ```

### The four steps on the activation page

1. Choose how this device is reached: choose according to the table above. If you choose "Fixed public IP", enter the public IPv4 address; IPv6 is optional.
2. Your SN (BNS) account: to register a new account, enter a username, an email address, an invitation code and an admin password (also used later to sign in to the Zone), and generate a recovery phrase of 12 words. The recovery phrase is the only way to recover the owner identity: write the words down in order and keep them safe. BNS is the decentralized name system of BuckyOS, and the username is the owner's name on BNS. If you have already registered, click "I already registered" and enter the username, the password and the recovery phrase.
3. Set up the domain: choose one of two.
   - Use the subdomain provided by SN, of the form `<username>.web3.buckyos.ai`. You do not need to handle DNS or certificates.
   - Use your own domain, for example `home.example.com`. Then choose who manages DNS: "Managed by SN" only needs one TXT record and one NS record added at your current DNS provider, and does not support a root domain; "DNS API" takes a token from your DNS provider, and the node writes the records and renews the certificate (for how to get one from each provider, see [DNS provider setup](dns-providers/README.md)); with "Manual", you add the records yourself and upload a wildcard certificate. For the certificate, you can choose "Issued and renewed automatically" (Let's Encrypt) or "Upload my own certificate"; see [Custom certificates](custom-cert.md). The page checks every 10 seconds, and you can only continue once all checks pass.
4. Confirm and activate: check the owner DID, the Zone DID and the access route. "Host account for your Agents" decides which Linux account Agents with host access use to run commands on this machine. By default none is set, which means Agents cannot run commands on this machine; choosing root gives those Agents full control of this server.

After you click "Activate", the node writes the identity and configuration and starts its first boot. When you activate through an SSH tunnel, the result page may say that it cannot confirm the boot succeeded. This is normal: open the Zone's domain in a browser to confirm.

### Offline activation without SN

Activation on the web page always needs an SN account. To avoid SN entirely, activate from the command line on the server. This gives a Zone with a `did:web:<domain>` identity, and the access mode is fixed to "Fixed public IP":

```bash
sudo systemctl stop buckyos.service
sudo /opt/buckyos/bin/buckyos provision check --root /opt/buckyos \
  --domain corp.example.com --owner-name admin \
  --owner-key-backup /secure-backup/corp-owner.pem
sudo /opt/buckyos/bin/buckyos provision activate --root /opt/buckyos \
  --domain corp.example.com --owner-name admin \
  --owner-key-backup /secure-backup/corp-owner.pem
sudo systemctl start buckyos.service
```

`check` only checks the arguments and the target directory, and writes nothing. `activate` generates the owner and device keys and writes the owner's private key to the new file given by `--owner-key-backup` (its directory must already exist); you type the admin password in the terminal. The service is stopped first so that nobody can activate this node through the activation page at the same time. Afterwards, `buckyos provision status --root /opt/buckyos` checks whether the files written by the offline activation are complete.

A Zone activated this way has no DNS configured and no HTTPS entry point:

- You add the domain's A/AAAA records yourself; `--public-ip` is only used to generate the record instructions.
- ZoneGateway (the Zone's external entry point) only serves HTTP on port 80 and does not listen on 443.
- After activation, you also cannot switch to SN hosting or DNS API, or upload a certificate, in "Settings": that only applies to Zones that configured domain hosting during activation.

If you need HTTPS, you have to provide it outside BuckyOS, for example with a reverse proxy in front of the server that holds a wildcard certificate for the domain, terminates TLS and forwards to port 80.

## Adding more nodes (planned)

> **Planned (partly implemented):** Adding nodes to an existing Zone to form a cluster of 3 or more OODs is not available yet. Both the activation page and `buckyos provision activate` only create one OOD (`ood1`), and the topology shown in "Cluster Manager" in Desktop is read-only. For the parts of multi-OOD support that are already implemented, see [BuckyOS Enterprise](README.md).

## Upgrade

Before upgrading, make a backup as described in [Key data, backup and restore](backup-and-key-data.md).

On a server installed from source, update with the new build output:

```bash
sudo systemctl stop buckyos.service
# On the build machine, copy the new files with the same two buckyos-install commands used for installation
B=$(sudo /opt/buckyos/bin/node-updater/node_updater --version)
sudo /opt/buckyos/bin/node-updater/node_updater migrate --root /opt/buckyos \
  --target-build "$B" --profile full --security-root /opt/buckyos/security \
  --mode interactive --result /root/migrate-result.json
sudo systemctl start buckyos.service
sudo /opt/buckyos/bin/node-updater/node_updater record-install --root /opt/buckyos --target-build "$B"
```

`buckyos-install` only copies files, so you run the data migration yourself: `migrate` converts the data to the new version's format. Start the service only if `status` in the result file is `success`. On failure, `recovery` in the result says whether the data was left unchanged; in that case, first restore the old version's program files, or restore from the backup. Set `--profile` to the edition type in `etc/product.json` (`full` if the file does not exist). `record-install` records that this installation is complete, so that the version shown in "Settings" and by `buckyos system info` is updated. This route does not check whether installed apps can load on the new version: apps developed with an SDK older than the new system requires will fail to load after the upgrade.

If you installed from a system package, install the package of the new version. The package's install script checks compatibility and migrates the data.

If you installed with the official installer, running the same install command again is the upgrade: it downloads and verifies the new version, uses `node_updater preflight` to check the compatibility of installed apps (if some app cannot load, an interactive run asks whether to continue, and `--silent` aborts; the server is not affected), stops the service, runs `node_updater migrate`, then replaces the program files and starts the service. If it is interrupted, running the same command again continues from the recorded stage. `--auto-update` is suited to your own scheduled job.

## Uninstallation

The identity files are all in the runtime directory, so deleting only the program files does not bring the node back to the unactivated state. To activate the node again as another Zone, use `node_updater reset` (see [Key data, backup and restore](backup-and-key-data.md)); you do not need to uninstall.

When you are sure the Zone on this node is no longer needed, back it up first, then disable the service, delete the app containers and volumes, and finally delete the runtime directory:

```bash
sudo systemctl disable --now buckyos.service
sudo rm -rf /etc/systemd/system/buckyos.service /etc/systemd/system/buckyos.service.d
sudo systemctl daemon-reload
sudo docker rm -f $(sudo docker ps -aq --filter label=buckyos.app_instance_id)
sudo docker volume rm $(sudo docker volume ls -q --filter name=buckyos-instance-) buckyos-tools
sudo rm -rf /opt/buckyos
```

If you installed from a system package, remove the package with `apt remove buckyos` (or `rpm -e buckyos`) after the third line. If you installed with the official installer, you can use its uninstall script `uninstall.sh` instead: by default it stops and deletes the service, ends the processes, and deletes the app containers and the program files, keeping the data, the configuration and the identity; `--delete-data` also deletes the data, while the identity is still kept; `--dry-run` only lists what would be deleted.

## Checking status and troubleshooting

First check whether the service is running:

```bash
systemctl status buckyos.service
```

On the server, the `buckyos` command-line tool runs with this node's device identity and needs root to read the device private key. When it runs non-interactively, add `--yes` to confirm using the device identity:

```bash
sudo /opt/buckyos/bin/buckyos --yes system info      # version, build number, release channel
sudo /opt/buckyos/bin/buckyos --yes system status    # host resources and configured services
sudo /opt/buckyos/bin/buckyos --yes log services     # services that have logs
sudo /opt/buckyos/bin/buckyos --yes log query --service node_daemon --level error --limit 100
sudo /opt/buckyos/bin/buckyos --yes log export --services scheduler,node_daemon --path /root/logs.zip
sudo /opt/buckyos/bin/buckyos --yes diagnostic collect --services scheduler,node_daemon
```

The `state` in `system status` comes from the host's CPU, memory and disk. The service list only lists configured services, and the status of each one is `unknown`, so it cannot tell you whether a single service is healthy; check the logs for that. `diagnostic collect` creates a task that collects a diagnostic bundle and waits for it to finish. Export the result's `bundle_id` with `diagnostic export <bundle_id> --path <file>`; diagnostic bundles are kept for 1 hour. The output of `log` and `diagnostic` is already redacted and can be sent to support staff.

The raw logs are in `/opt/buckyos/logs/<service>/`, for example `logs/node_daemon/node_daemon.<pid>.log`. To change the log level, create `logs/log_settings.cfg` (TOML) and set `level` in the `[default]` section or in a section named after the service. It takes effect the next time the service starts.

Where to start in common cases:

- The activation page does not open: check whether `buckyos.service` is running, whether the node has already been activated (port 3182 closes after activation), and whether the SSH tunnel is still connected.
- The domain does not open after activation: the activation result page tells you whether the node has not finished starting, the domain does not resolve yet, or the certificate or forwarding is not ready. If you are on the same LAN as the server, your router may not support reaching its own public address from inside; try over mobile data.
- Domain and certificate: sign in to the Zone's desktop (Desktop, the BuckyOS desktop opened in a browser) as the owner, and look at the checks and the certificate status in "Settings" > "Zone Config" > "Domain and certificate". If the certificate keeps failing to be issued, the system stops requesting it; after you fix the cause, click "Request again".
- Ports: on the server, use `ss -ltn` to see whether 80, 443 and 2980 are listening, then confirm from outside that the firewall lets them through.
- An Agent or script host app fails to deploy: check whether the server has the two images `paios/aios` and `paios/exttool`.

## Implementation

- `src/kernel/node_daemon/`: node-daemon; `src/active_server.rs` is the activation service (port 3182), and `src/paios_images.rs` looks up the container images
- `src/kernel/node_active/`: the activation page front end; its text is in `res/zh.json`
- `src/kernel/node_daemon/src/domain/`: checks for your own domain, writing DNS records, and certificate sources
- `src/kernel/node_updater/`: compatibility checks and data migration on upgrade (`preflight`, `migrate`), installation records (`record-install`), and backup and restore
- `src/kernel/buckyos-api/src/completed_install.rs`, `src/kernel/sys_config_service/src/install_info.rs`: installation records and the displayed version
- `src/bucky_project.yaml`: the installed modules and the data paths; both `buckyos-install` and packaging read it
- `src/buckyos-build.py`: the BuckyOS build entry point
- `../buckyos-devkit/src/install.py`, `../buckyos-devkit/pyproject.toml`: the implementation of `buckyos-install`, and the entry points of commands such as `buckyos-build`
- `src/make_config.ts`: generates the `release` and `nightly` network configurations
- `../buckyos-base/src/buckyos-kit/src/machine_config.rs`: reading `etc/machine.json` and its defaults
- `make_local_pkg.py`, `src/publish/`: building `.deb` and `.rpm` packages; the install scripts are in `src/publish/deb_pkg/`
- `../buckyos-websdk/cli/modules/provision.ts`, `../buckyos-websdk/src/provision_activate.ts`: `buckyos provision` offline activation
- `../buckyos-websdk/cli/modules/system.ts`, `log.ts`, `diagnostic.ts`: the `buckyos system`, `log` and `diagnostic` commands
- `src/kernel/scheduler/src/system_config_agent.rs`: the conditions for generating ZoneGateway port 443 (`zone_tls`)
- `src/frame/desktop/src/app/settings/components/domain/`: "Domain and certificate" in Desktop
- `../buckyos-base/src/buckyos-kit/src/log_util.rs`: the log directory and `logs/log_settings.cfg`

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [BuckyOS enterprise deployment guide (design draft)](../../design/sdk/buckyos-deploy.md)
