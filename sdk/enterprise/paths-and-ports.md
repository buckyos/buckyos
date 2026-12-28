<!-- source: sdk/zh_CN/enterprise/paths-and-ports.md blob: 7f8be26505a9b767abe7a6afa7382d84e0f3b098 -->
# Paths and ports

This article lists the directories and ports BuckyOS uses on a server: what each subdirectory of the runtime directory holds, which ones to back up and which ones can be cleaned up, which host directories app containers can see; which ports must be open to the outside, and which should only be reached from the machine itself. It is for administrators who plan deployment, firewalls and backups. For the paths that app developers see, see [Porting an existing app](../app-port-existing.md).

## Runtime directory

The programs and data of BuckyOS are all in the runtime directory, written `$BUCKYOS_ROOT` in the documentation. On Linux, the default is `/opt/buckyos/`.

Programs determine the runtime directory in this order:

1. The environment variable `BUCKYOS_ROOT`.
2. Searching upward from the program's own directory for a directory that contains `applist.json` (that is, `bin/`); its parent is the runtime directory.
3. If neither applies, the default.

`security/` is under the runtime directory by default; the environment variable `BUCKYOS_SECURITY_ROOT` can put it elsewhere.

### Subdirectories

| Directory | Contents | Backup |
| --- | --- | --- |
| `bin/` | System programs, one subdirectory per service, such as `bin/node-daemon/` and `bin/node-updater/`; the packages of installed apps (`bin/pkgs/`); `bin/applist.json` | Only `applist.json` is backed up |
| `libexec/` | Scripts and SDK for the `buckyos` command-line tool and the Agent tools | Not backed up |
| `tools/` | Extension tools: ffmpeg, pandoc, python3 and other tool packages shared by all Agents on the node, installed by the system | Not backed up |
| `etc/` | Configuration: node identity, Zone document, gateway configuration, the network the node belongs to | Backed up, except files installed with the programs and files specific to this machine |
| `security/` | Private keys and sensitive configuration | Backed up |
| `local/` | Service data for this machine, including the system-config database | Backed up, except caches |
| `data/` | User files, app data, service databases, Zone shared data | Backed up, except `data/cache/` |
| `storage/` | Persistent kernel storage: NamedStore (stores objects and file chunks by content address) | Backed up |
| `logs/` | Logs of each service | Not backed up |
| `tmp/` | Temporary files | Not backed up |
| `share/`, `licenses/` | License texts | Not backed up |

The "Backup" column means what `node_updater export` covers; see [Key data, backup and restore](backup-and-key-data.md).

### Files to know

`etc/`:

- `node_identity.json`: which Zone and which owner this node belongs to, and the node's DID. If this file exists, the node has been activated.
- `zone_document.jwt`: the Zone document signed by the owner. `<Zone hostname>.zone_lkgs.json` is the last accepted Zone document; `<Zone hostname>.zone.json` is a local override file, used by nodes activated offline from the command line. For how they are used at boot, see [Kernel flow: boot](../../doc/flow-boot.md).
- `machine.json`: the network the node joins (`buckyos.ai` or `buckyos.io`). `product.json`: the edition type; `full` runs containers, `lite` does not; without this file, `full` is assumed. These two files belong to this installation and this machine, not to the Zone, so they are not backed up.
- `boot_gateway.yaml`, `cyfs_gateway.yaml`, `node_gateway*.json`, `user_gateway.yaml`, `post_gateway.yaml`: gateway configuration.
- `scheduler/`: the scheduler's public boot templates.
- `host_account.json`: the Linux account used on this machine by Agents with host access.

`security/`:

- `start_config.json`: the boot configuration written during activation. It contains the owner document, the Zone name, a digest of the admin password, and the domain hosting mode. It is used to initialize system-config at the first boot.
- `<device name>.<Zone hostname>/` (for example `ood1.home.example.com/`): this node's device private key.
- `dns_credentials/<id>.json`: the DNS provider token. It only exists if DNS is set to "DNS API". File permissions 0600, directory 0700.
- `<domain>/`, `_.<domain>/`: the private key `server.private.pem` of the Zone domain certificate. The public part of the certificate, `server.fullchain.pem` and `server.meta.json`, is in the directories of the same names under `local/identity/`.
- `scheduler/`: the scheduler's private boot templates.

`local/`:

- `system_config/`: the system-config database. system-config is the Zone's key-value store: users, devices, service and app configuration, and permissions are all here. It is the single source of the Zone's configuration.
- `identity/`: the device's DID Document, and the public part of the Zone domain certificate.
- `kmsg/`, `node_daemon/`, `task-manager/` and others: each service's state on this machine. `did_docs/` is a cache of DID Documents.

`data/`:

- `home/<user>/`: the user's files. In it, `.local/share/<app ID>/` holds app data, and `agents/<Agent ID>/` is an Agent's working directory (AgentRoot).
- `srv/library/`: the library shared within the Zone. `srv/publish/`: content the Zone publishes to the outside. `srv/<service>/`: a service's persistent data.
- `<service>/`, `<user>/<app>/`: the relational databases (SQLite) of system services and apps. `.fsdb/`: the database of the file service (nfs-server), which records file permissions, shares and similar information.
- `var/<service>/`: a service's runtime data, for example sign-in sessions and gateway state.
- `cache/`: caches that services can rebuild, under `cache/<service>/`; the weights of local models are also here (`cache/local-models/weights/`). The `*.pikg` files directly under `cache/` are the packages of the built-in apps installed with the system.

`storage/`: `named_store.json` lists the storage locations of NamedStore. By default they are the subdirectories `named_store1`, `named_store2` and so on in the same directory, but they can also point outside the runtime directory. `apps/<instance key>/` is the own storage of each app instance (script host apps, Agents).

Outside the runtime directory, BuckyOS also uses:

- `/etc/systemd/system/buckyos.service`: the system service unit.
- `/tmp/buckyos/`: temporary files of apps and services.
- Docker named volumes: one `buckyos-instance-<instance key>` per app instance, plus the extension tools volume `buckyos-tools` shared by all Agents (on Linux, its content is the `tools/` directory under the runtime directory).
- The Docker images `paios/aios` (the runtime environment for apps and Agents) and `paios/exttool` (the initial content of the extension tools).

### What can be cleaned up and what must not be touched

Can be cleaned up:

- `logs/`: old log files.
- `tmp/` and `/tmp/buckyos/`: temporary files.
- `data/cache/<service>/`: caches that can be rebuilt. When space is tight, clean them up after stopping the service; the cost is downloading or computing them again. After the weights of local models are deleted, they have to be downloaded again. Do not delete the `*.pikg` files under `data/cache/`.

Do not change or delete by hand: `etc/`, `security/`, `local/`, `storage/`, and the parts of `data/` other than `cache/`. Although `local/` is called "local data", the system-config database is in it; deleting it means losing the configuration of the whole Zone.

For how to handle these directories on uninstallation, see the "Uninstallation" section of the [Enterprise deployment guide](deploy.md).

### What app containers can see

Apps and Agents run in Docker containers and can only see the directories mounted into them:

| Path in the container | Location on the host | Access |
| --- | --- | --- |
| `/mnt/buckyos/pkg` | The app's package | Read-only |
| `/opt/buckyos/instance` | The Docker named volume of this app instance, holding the working copy of the package and the dependency cache | Read-write |
| `/opt/buckyos/data/home/<user>/.local/share/<app ID>`; for an Agent, `/opt/buckyos/data/home/<user>/agents/<app ID>` | The same path under the runtime directory, that is `data/home/<user>/…` | Read-write |
| `/opt/buckyos/logs` | `logs/apps/<instance key>/` | Read-write |
| `/opt/buckyos/storage` | `storage/apps/<instance key>/` | Read-write |
| `/opt/buckyos/tools` | The extension tools volume `buckyos-tools` | Read-only |
| `/opt/buckyos/etc` | `etc/` | Read-only |

`<instance key>` is a hash value, one per app instance. Agent containers additionally mount the `buckyos` command-line tool read-only (`/opt/buckyos/libexec/buckyos-tool`); Agents with home directory access can also see the owner's whole `data/home/<user>/`. Apps can also declare extra mounts in their package; on the host side, these are limited to the runtime directory.

When the server has SELinux enabled, a container can write only to files labeled `container_file_t`. Each time Docker starts a container, it gives this label (mount option `z`) to the read-write directories in the table and to the read-write folders an app mounts that are actually under `data/`, so they are also relabeled at the next start after a backup is restored; read-only mounts are not changed. Folders actually outside `data/` (for example a disk mounted in Files) are not relabeled. When a container cannot write to one, the node-daemon log has a warning naming the mount; for the container to write to it, the administrator labels it.

`security/` is never mounted into a container. If `start_config.json` or `ca_key.pem` appears in `etc/`, or `etc/scheduler/boot.template.toml` contains a private key, node-daemon refuses to create containers and asks you to move them to `security/` first.

## Ports

### Ports to open to the Internet

Only the three ports below may need to be reached from the Internet. Which ones to open depends on the access mode chosen during activation (see the [Enterprise deployment guide](deploy.md)):

| Port | Protocol | Purpose |
| --- | --- | --- |
| 80 | TCP | HTTP entry of ZoneGateway (the Zone's external entry point) |
| 443 | TCP | HTTPS entry of ZoneGateway. The scheduler configures it when the Zone has an SN account or has domain hosting enabled for your own domain. A Zone activated offline from the command line can configure a TLS listener and certificate in `etc/post_gateway.yaml` |
| 2980 | TCP | Default port of the rtcp tunnel; it can be changed during activation. rtcp is a tunnel protocol authenticated by device DIDs; devices and clients in the Zone use it to connect directly |

ZoneGateway is provided by cyfs-gateway. It handles public access, TLS termination, and routing requests to each service by subdomain; see [Kernel: cyfs-gateway](../../doc/kernel-gateway.md).

### Ports for local or LAN access only

Do not open the ports below to the Internet. Most of them listen on all addresses (those listening only on `127.0.0.1` are noted), so a firewall has to block access from outside.

| Port | Service | Notes |
| --- | --- | --- |
| 3180 | NodeGateway | The single entry point of this node, that is, the local cyfs-gateway |
| 3181 | node-daemon | HTTP entry `/kapi/kevent` of kevent (kernel event notification) |
| 3182 | Activation page | Only listens while the node is not activated; closed after activation |
| 3183 | node-daemon | Native TCP entry of kevent, for apps in containers |
| 3184 | Node Executor | Entry for running commands on the node. Listens only on `127.0.0.1`, and only exists when enabled in the node settings; remote devices come in through rtcp |
| 3185 | NodeGateway | SOCKS5 entry of Node Executor. By source address, it only accepts `127.*` and `172.*` (the network segment of the Docker bridge) |
| 3186 | NodeGateway | SOCKS5 exit for cross-Zone access. Listens only on `127.0.0.1` |
| 3200 | system-config | |
| 3300 | verify-hub | Unified sign-in and issuing of session tokens |
| 3380 | task-manager | |
| 3400 | scheduler | The scheduler |
| 13451 | NodeGateway | The gateway's control interface. Listens only on `127.0.0.1` and only accepts tokens signed with the gateway's local private key; node-daemon uses it to query tunnel status |

The two kevent entries do not check the caller's identity. This is one of the reasons why 3181 and 3183 must be kept behind the firewall.

The other system services use 4000–4999:

| Port | Service | Port | Service |
| --- | --- | --- | --- |
| 4000 | repo-service | 4070 | workflow |
| 4020 | control-panel | 4110 | nfs-server (listens only on `127.0.0.1`) |
| 4030 | kmsg | 4120 | aiworkspace (listens only on `127.0.0.1`) |
| 4040 | aicc | 4130 | homestation |
| 4050 | msg-center | 4140 | local-models (listens only on `127.0.0.1`) |

The ports of system services are assigned by the scheduler and are fixed. For what each service does, see [Default system services](../../doc/system-services.md).

There is also one UDP port: 4122, the media port for voice in AiWorkspace sessions. It listens on this machine's outbound address and on `127.0.0.1`. Browsers connect to this address directly, without relaying, so browsers taking part in voice must be able to reach it directly. Set `AIWS_MEDIA_PORT` in the environment variables of aiworkspace to change the port, or set it to `off` to turn voice off.

> **Planned (partly implemented):** In a Zone with several OODs, the OODs discover each other on the LAN over UDP 2980 (the same port number as rtcp's TCP 2980, but a different protocol), and reach each other's ports such as 3200 through rtcp. The code for this exists, but Zones with several OODs cannot fully run yet, and a node with a single OOD does not listen on UDP 2980.

### App ports

App ports start at 10000, with a range of 16 ports per app: the main service (`www`) uses `10000 + index × 16`. 10080 is a port that browsers refuse to access; if the main service lands on it, 10081 is used instead. The inference engine of local models uses `10000 + index × 16 + 8` in the same range, and listens only on `127.0.0.1`. The index is assigned when the app is installed and does not change afterwards, so the ports do not change either. Docker maps the port of an app's main service to all addresses of the host, so it too has to be blocked by the firewall. Clients should read the result of service discovery instead of computing the port from the formula.

On user computers, the BuckyOS App may listen on `127.0.0.1:3187` to provide proxy configuration to the system browser. This has nothing to do with the server.

## Implementation

- `../buckyos-base/src/buckyos-kit/src/path.rs`: the order for determining the runtime directory, and helper functions for each service's directories
- `src/bucky_project.yaml`: the installed modules (program files) and the data paths
- `src/rootfs/`: the template of the runtime directory; `src/rootfs/etc/boot_gateway.yaml` defines ports 80, 3180, 3185, 3186 and the rtcp port
- `src/kernel/node_updater/src/backup/scope.rs`: the paths included in and excluded from backups
- `src/kernel/node_daemon/src/app_loader.rs`: container mounts and the check for sensitive files in `etc/`
- `src/kernel/node_daemon/src/paios_images.rs`: the `paios` images and the extension tools volume `buckyos-tools`
- `src/kernel/buckyos-api/src/product.rs`: `etc/product.json` and the edition type
- `src/kernel/node_daemon/src/kevent_server.rs`: kevent ports 3181 and 3183
- `src/kernel/node_daemon/src/finder.rs`: LAN discovery with several OODs (UDP 2980)
- `src/kernel/node_daemon/src/active_server.rs`: activation page port 3182
- `src/kernel/scheduler/src/system_config_builder.rs`: port assignment for system services
- `src/kernel/scheduler/src/system_config_agent.rs`: ZoneGateway port 443 (`zone_tls`)
- `src/kernel/scheduler/src/scheduler.rs`: the assignment rules for app ports
- `src/kernel/buckyos-api/src/`: the port constants of each service (`*_SERVICE_PORT`, `BASE_APP_PORT`); `local_models.rs` has the port of the local model engine
- `src/frame/aiworkspace/server/src/media.rs`: the UDP port for session voice
- `../buckyos-base/src/buckyos-kit/src/log_util.rs`: the log directory and `logs/log_settings.cfg`

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [Paths in BuckyOS](../../design/path_usage.md)
- [Key data in the system](<../../design/key data.md>)
