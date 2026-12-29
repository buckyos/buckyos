<!-- source: sdk/zh_CN/enterprise/backup-and-key-data.md blob: 9e7eb246d2a1067e43e33099653644756b8f205d -->
# Key data, backup and restore

This article is for administrators responsible for the data safety of BuckyOS servers: which data in a Zone is key, and what happens if each piece is lost; how to back up with `node_updater`; how to restore to the same machine, or to another machine or another host system. For a full description of each directory, see [Paths and ports](paths-and-ports.md).

## Key data

The data of a Zone is in three layers: the owner's identity is in the owner's own hands; the node's identity and the Zone's configuration are on the node; above that are the data of users and services.

### Not on the server: the owner's private key

The private key of the owner (the person who owns the Zone, also the first user created during activation) is not stored on the server:

- With activation on the web page, the private key is generated from the 12-word recovery phrase the owner wrote down; the recovery phrase is its backup.
- With offline activation from the command line, it is the file written by `buckyos provision activate --owner-key-backup`.

Server backups do not contain it. If the recovery phrase or the private key file is lost, the owner identity cannot be recovered, and operations that need the owner's signature cannot be done either, for example reissuing the device document when restoring to a different edition type. Keep them separately and offline.

### Key data on the node

| Data | Location (relative to the runtime directory) | Notes |
| --- | --- | --- |
| Node identity | `etc/node_identity.json` | The node only counts as activated if this exists. Without it, the node goes back to waiting for activation |
| Device DID Document and private key | `local/identity/<device name>.<Zone hostname>/`, `security/<device name>.<Zone hostname>/` | If the device private key is lost, SN and other Zones no longer recognize this device |
| Boot configuration | `security/start_config.json` | Contains the owner document, the Zone name, a digest of the admin password and the domain hosting mode; the node uses it to initialize system-config at the first boot |
| Zone document | `etc/zone_document.jwt` and others | The Zone's boot information, signed by the owner |
| system-config database | `local/system_config/` | All the Zone's configuration: users, devices, service and app configuration, permissions, verify-hub's signing private key. Losing it means losing the Zone |
| Service and app databases | `data/<service>/`, `data/<user>/<app>/`, `data/.fsdb/` | Messages, tasks, workspaces, file permissions, share records and so on |
| User files and Agent working directories | `data/home/<user>/` | The user's own files, app data, and the working directory of each Agent |
| Zone shared data | `data/srv/library/`, `data/srv/publish/` | The library shared within the Zone and the content published to the outside |
| Object storage | `storage/` | Objects and file chunks in NamedStore; the actual data of many services is here |
| DNS provider token | `security/dns_credentials/` | You can create a new one in the provider's console |
| Zone domain certificate | `local/identity/<domain>/`, `local/identity/_.<domain>/`; the private key in the directories of the same names in `security/` | If an automatically issued certificate is lost, the system issues a new one. An uploaded certificate (`renewal.manager` is `manual` in `server.meta.json`) cannot be recovered by the system: download it again from the CA or have it reissued |

Data that is not key and can be rebuilt if lost: the program files (`bin/`, except `applist.json`), `libexec/`, the extension tools `tools/`, the logs `logs/`, the caches `data/cache/`, temporary files, and each app instance's Docker named volume and the container images.

## The backup tool: node_updater

Backup and restore of a whole machine are done by `node_updater`, located at `/opt/buckyos/bin/node-updater/node_updater`. Run it as root, because it reads and writes the whole runtime directory. Users of BuckyOS Desktop do the same thing in "Backup and restore" in the BuckyOS App, which also calls it.

| Subcommand | Effect |
| --- | --- |
| `status` | The node's state: whether it is activated, the owner, whether it is running, whether an operation is unfinished |
| `export` | Exports the node's data to a new backup directory |
| `inspect` | Checks whether a backup is complete, and whether this node can restore it |
| `import` | Restores a backup to an empty node |
| `reset` | Brings the node back to the freshly installed, unactivated state |
| `verify` | After a restore, visits each external address recorded in the backup to confirm it still works |

Each subcommand writes its result as JSON to the path given by `--result`. The `status` in the result gives success or the reason for refusal, for example `not_stopped` (the service is still running), `not_empty` (the target node is not empty) or `no_space` (not enough space at the target).

```bash
sudo /opt/buckyos/bin/node-updater/node_updater status --root /opt/buckyos --result /root/status.json
```

### Design trade-offs

- The service is stopped during export. The databases and the object storage are written to all the time while running; copying them while stopped is what guarantees consistency. The Zone cannot be reached during the export. After the copy, the tool confirms that the service was not started and the data not changed during that time; otherwise it deletes what this run wrote and returns `source_changed`.
- The backup is not encrypted: it is an ordinary folder. It contains the device private key, the DNS token, the certificate private key and all the data; keep it as carefully as you would a hard disk. You can process it further with your own tools, for example compress it, encrypt it, or sync it to a NAS.
- The backup does not depend on the host system. Files are stored by their path relative to the runtime directory, and can be restored across Linux, Windows and macOS. For this, file names are checked before export: if a name cannot be stored on some host system (for example it contains `:`), the export is refused (`unportable_names`) and the result lists these names. Rename them and export again, or add `--no-validate` to skip the check, at the cost that this backup cannot be restored on some systems.
- Only Zones with a single OOD are supported. When the Zone document has more than one OOD, export returns `unsupported_topology`.

## Backup

```bash
sudo /opt/buckyos/bin/node-updater/node_updater export \
  --root /opt/buckyos --dest /backup --stop \
  --result /root/export-result.json
```

- `--dest` must be an existing directory, and must not be inside the runtime directory.
- `--stop` means that if the service is running, it is stopped first and started again after the export; without it, the export is refused while the service is running. Add `--leave-stopped` to leave the service stopped after the export, which is what you want when migrating to another machine.
- `--dry-run` only scans: it estimates the size and checks the target space and the file names, without stopping the service or copying.

The export produces `/backup/BuckyOS-Backup-<Zone hostname>-<UTC time>/`, which contains:

- `backup.json`: the manifest. Only a backup whose `state` is `complete` is complete.
- `index/files.jsonl`: the path and digest of each file.
- `payload/`: the data, stored by path relative to the runtime directory.
- `verify/checklist.json`: the addresses that were published to the outside, used for acceptance checks after a restore.

The backup includes `data/`, `storage/`, `local/`, `etc/`, `security/` and `bin/applist.json`, but not the program files in them, the files that belong to this machine (such as `etc/machine.json` and `etc/product.json`), or caches. Storage locations outside the runtime directory that `storage/named_store.json` points to are also exported; in the backup they are placed under `storage/<storage ID>/`, and after a restore they are in the new machine's `storage/`. App packages, container images and dependency caches are not in the backup; after a restore, the system prepares them again, which needs Internet access for the downloads.

The target needs 5% more space than the data, and at least 64 MB more. If the target is FAT32 and there are files of 4 GB or more, the export is refused. The backup directory and files are owned by the user who ran `sudo`, with permissions 0700 and 0600.

> **Planned:** Scheduled backups, incremental backups, and backups to a Zone or to the cloud are not implemented yet. Today every export is a full copy and requires stopping the service. Backup and restore of Zones with several OODs are part of the cluster capabilities of BuckyOS Enterprise, which are also planned.

## Restore

A restore can only write to an empty node: one that is freshly installed, not activated and has no data. An activated node or a node with data is refused (`not_empty`); clear it with `reset` first.

### Restoring to another machine

1. Install BuckyOS on the new server and do not activate it. The network configuration `etc/machine.json` must be the same as before (see the [Enterprise deployment guide](deploy.md)); if the backup comes from `buckyos.ai` and the new node joins `buckyos.io` (or the other way round), `environment_mismatch` is returned.
2. Copy the backup directory to the new server.
3. Inspect the backup. With `--deep`, the digest of every file is checked:

   ```bash
   sudo /opt/buckyos/bin/node-updater/node_updater inspect \
     --backup /backup/BuckyOS-Backup-<...> --root /opt/buckyos --deep \
     --result /root/inspect-result.json
   ```

4. Import:

   ```bash
   sudo /opt/buckyos/bin/node-updater/node_updater import \
     --root /opt/buckyos --backup /backup/BuckyOS-Backup-<...> \
     --skip-owner-check --stop --start-after --mode interactive \
     --result /root/import-result.json
   ```

5. After it starts, run the acceptance check:

   ```bash
   sudo /opt/buckyos/bin/node-updater/node_updater verify \
     --backup /backup/BuckyOS-Backup-<...> --via local \
     --result /root/verify-result.json
   ```

The import writes the data first and the identity last; if it fails midway, the node goes back to being empty and you can simply run it again. `--stop` first stops the freshly installed service, and `--start-after` starts it after the import. `--mode` is required: `interactive` asks when needed, `silent` does not ask.

About the owner's confirmation: the import needs a recovery proof signed by the owner (`--owner-proof`), which proves that the owner agreed to this restore. The BuckyOS App generates it automatically when restoring, valid for 10 minutes. When you restore from the command line on the server, the operator already has root privileges and can skip it with `--skip-owner-check`.

When the edition type differs (for example, restoring a backup of the Lite edition of Desktop to the full edition on Linux), `inspect` gives a device document that the owner has to sign again; pass it to `import` with `--device-doc`. If you use `--skip-owner-check` without providing it, the import completes as usual, but warns that some apps may not be scheduled to run.

`verify --via local` visits the addresses recorded in the backup from this machine: file shares, Public content, `/ndn/` objects, and the external addresses of HomeStation and AiWorkspace. After the external access path (SN or DNS) has been switched to the new machine, run the acceptance check again from the Internet with `--via public`. If the Zone uses a certificate issued by a private CA, add `--ca <root certificate PEM>`. `--wait-secs` sets the maximum number of seconds to wait for the services to be ready; the default is 300.

If the new machine's public address differs from the old one, check that the domain's A/AAAA records already point to the new address. After restoring to the new machine, do not start the same node on the old machine again: the same node identity cannot run on two machines at once.

### Differences when changing host system

When restoring across Linux, Windows and macOS, the tool converts the way paths are written. Some things are not fully kept:

- The Linux account that Agents use on the host (`etc/host_account.json`) is only restored if the new machine is also Linux and has this account; otherwise set it again.
- The content in Agent workspaces that depends on the host system has to be rebuilt.
- App instance volumes and Agent caches are not in the backup; for example, the sign-in state of the Agent browser is lost.

### Returning to a backup on the same machine

Reset first, then import:

```bash
sudo /opt/buckyos/bin/node-updater/node_updater reset \
  --root /opt/buckyos --stop --mode interactive \
  --result /root/reset-result.json
```

`reset` deletes the data area (`data/`, `storage/`, `local/`, and the content of `etc/` and `security/` that belongs to the Zone), keeps the program files and the files that belong to this machine, and the node goes back to the unactivated state. Before deleting, it backs up the identity files (node identity, Zone document, private keys of the device and certificates, DNS token and so on) to the directory given by `--identity-backup`. If none is given, they go to `buckyos_backup/` in the home directory of the user who ran `sudo`, in a directory named like `BuckyOS-Identity-<Zone hostname>-<UTC time>`. With `--mode silent`, add `--yes` to confirm. Add `--start-after` to start the service after the reset; the node then waits for activation.

After the reset, restore with the `import` above. `reset` is also the way to activate a node again as another Zone: the identity files are all in the runtime directory, so deleting only the program files does not bring the node back to the unactivated state.

## Implementation

- `src/kernel/node_updater/src/main.rs`: the command-line entry point and the arguments of each subcommand
- `src/kernel/node_updater/src/backup/scope.rs`: the paths included in and excluded from backups, the scope of deletion for `reset`, and the scope of the identity backup
- `src/kernel/node_updater/src/backup/export.rs`: export, the single-OOD check, the space check, NamedStore outside the runtime directory, naming of the backup directory
- `src/kernel/node_updater/src/backup/inspect.rs`: backup inspection, whether the network matches
- `src/kernel/node_updater/src/backup/import.rs`: import, the empty-node check, the owner's recovery proof
- `src/kernel/node_updater/src/backup/convert.rs`: conversion when restoring across host systems
- `src/kernel/node_updater/src/backup/reset.rs`: reset, and the identity backup before reset
- `src/kernel/node_updater/src/backup/verify.rs`: acceptance checks of addresses after a restore
- `src/kernel/node_updater/src/backup/live.rs`: deciding whether the service is running, stopping and starting it
- `src/kernel/node_updater/src/backup/device_doc.rs`: the device document re-signed when the edition type changes
- `buckyos-node-control` (`crates/node-control` in [buckyos-client-libs](https://github.com/buckyos/buckyos-client-libs)): stopping and starting `buckyos.service` through systemd on Linux
- `src/kernel/buckyos-api/src/backup_checklist.rs`: shared types of the acceptance checklist; each service's checklist is in `src/frame/nfs_server/src/backup_checklist.rs`, `src/frame/homestation/src/backup_checklist.rs` and `src/frame/aiworkspace/store/src/backup_checklist.rs`
- `src/kernel/buckyos-api/src/portable_name.rs`: the file name rules across host systems

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [Key data in the system](<../../design/key data.md>)
- [Paths in BuckyOS](../../design/path_usage.md)
