<!-- source: doc/zh_CN/kernel-storage.md blob: c9d1d7401cf58d0a8fe9cf632021eb5a81d2170c -->
# Kernel: RDB, DFS and NamedStore

For BuckyOS to be able to back up, restore and migrate between devices, the system must know what each piece of data is, who it belongs to, and whether losing it matters. So BuckyOS does not let services and apps write files into directories at will; instead, it provides several kinds of storage resources: relational database (RDB, Relational Database) instances; NamedStore, accessed by object ID; buckets, which express "what to keep" on top of NamedStore; and a file system for data that really needs folder semantics. This article covers which categories data falls into, which resource each uses, where it lands in the runtime directory, and the differences between a Zone with only one OOD (Owner Online Device, the node that hosts core services such as system-config) and a Zone with several nodes. It is for developers who design persistent data for services or apps, and for operators who need to understand the scope of backups; after reading it, you should be able to choose the right place for a new piece of data and find it under `/opt/buckyos/`.

## Categories of data

| Data | Stored with | Accessed by | Lands in |
| --- | --- | --- | --- |
| Zone configuration: users, devices, services, permissions, scheduling results | system-config (the Zone's KV source of truth) | kRPC | `local/system_config/` on the OOD |
| Structured business records | RDB instances | A connection string obtained from `rdb_mgr` in `buckyos-api` | By partition, see below |
| Immutable objects and file contents | NamedStore | Object ID | `storage/named_store*/` |
| "I want to keep these objects" | Buckets | nfs-server's `bucket.*` and `/bucket/v1` | Index in `data/nfs-server/bucket-index.db`, content in NamedStore |
| Data that needs folder semantics: user files, Agent working directories, compatibility with older apps | The file system provided by nfs-server | `cyfs:///`, `/nfs/v1` | `data/` |
| Messages that must be delivered | kmsg | kRPC | `local/kmsg/` |

Identities and keys (`etc/`, `security/`, `local/identity/`) are handled differently; see [Key data, backup and restore](../sdk/enterprise/backup-and-key-data.md). For kmsg, see [Kernel flow: kevent and kmsg](flow-kevent-kmsg.md); for system-config, see [Kernel: system-config](kernel-system-config.md).

To choose where a new piece of data goes, ask four questions in order:

1. Is it a structured record that will be queried by field? If so, use RDB. In the tables, store object IDs or names in buckets, not local paths.
2. Is it an immutable object (a message, a post, a package, a snapshot)? If so, write it into NamedStore, then bind it into a bucket of type `object`.
3. Is it a run of bytes (an uploaded file, an image, a build artifact)? If so, write it into NamedStore, then bind it into a bucket of type `data`.
4. Must it have file system semantics (a user folder, something an external program must open by path)? Only then use the file system.

## RDB: database instances managed by the system

Services and apps do not decide where their SQLite files go. They declare `rdb_instances` in their service spec or app manifest, and at run time they use `rdb_mgr::get_rdb_instance` to get a connection string by instance name. The declarations of system services are written in the scheduler's `system_config_builder.rs` and stored in `services/<name>/spec` in system-config; those of apps are in `users/<user>/apps/<appid>/spec`.

An instance's configuration includes:

- `backend`: `sqlite` (default) or `postgres`;
- `version` and `schema`: one set of table-creation statements per backend;
- `connection`: the connection string, which can be left out;
- `partitions`: which partitions to use.

When `connection` is left out, the SQLite database is `<partition_dir>/<instance_name>.db`. When you write the connection string yourself, the path must be expanded from the placeholder `$partdata` (or `$appdata`); absolute paths are not allowed, nor is using `../` to escape the partition directory. The Postgres backend requires an explicitly configured connection string.

The partition determines the directory of the database file, and also its lifecycle:

| Partition | System services | Apps | Meaning |
| --- | --- | --- | --- |
| `user_data` (default) | `data/<appid>/` | `data/<user>/<appid>/` | Data of the user or of the Zone |
| `cache` | `data/cache/<appid>/` | `data/cache/<user>/<appid>/` | Derived data that can be rebuilt |
| `local` | `local/<appid>/` | Not allowed | Local machine run-time state; if lost, rebuilt from an empty database |
| `storage` | `storage/<appid>/` | Not allowed | Persistent data of kernel infrastructure |

On a development Zone you can see files like these:

- Under `data/msg-center/` are msg-center's databases;
- `data/nfs-server/bucket-index.db` is the bucket index, which is itself an RDB instance in the `user_data` partition;
- task-manager's instance declares both the `user_data` and the `local` partitions, with databases in `data/task-manager/` and `local/task-manager/` respectively.

> **Planned:** Distributed RDB is not implemented. The `storage` partition only reserves a place for it; today all instances are local SQLite files.

## NamedStore: access by object ID

A named object is an immutable object identified by a content hash; its identifier is called an object ID, which is computed from the content and can be verified without going online. NamedStore keeps two kinds of things by object ID:

- Objects: FileObject, DirObject and various structured objects, whose bodies are stored in SQLite tables;
- Chunks: the blocks that a file's content is cut into, each stored as a file.

Each node's NamedStore is described by `storage/named_store.json`. The default configuration has three shards, `named_store1`, `named_store2` and `named_store3`, with equal weights. On write, Maglev consistent hashing picks a shard by object ID. Each shard directory contains:

- `named_store.db`: objects, chunk states, pins, reference relations;
- `chunks/`: chunk files.

A chunk can also be registered as a "local link" to an existing local file, without making another copy. The weight files of local models are registered this way.

Different processes access NamedStore in different ways:

- Processes whose runtime type is `Kernel` or `KernelService` (system services started directly by node-daemon, such as msg-center and nfs-server) open the local node's NamedStore directly with `get_local_named_store`, and can pin.
- Apps and Agents access nfs-server's `/ndm/proxy/v1` proxy through the local gateway; clients outside the Zone access the same proxy through the Zone's public address, and permissions are decided by nfs-server. Browser uploads go through `/ndm/v1/uploads` (tus-compatible chunked upload).

An object ID itself carries neither a responsibility to retain the object nor read permission. Whether an object is kept depends on whether it has a pin (a retention mark):

- Each pin records a holder and a scope. `Recursive` keeps the object together with its child objects and chunks, `Lease` keeps only the object itself, and `Skeleton` keeps the object itself and stops the cascade downward.
- Objects and chunks that have no pin, are not referenced by other objects and are not referenced by the file system are deleted by garbage collection (GC). Either is deleted only 24 hours after its last read or write, so that whoever wrote it has time to retain it.

On a development Zone, the holders of the vast majority of pins in the first shard start with `bucket:`, that is, they are buckets. There are also a few short-term holds during processing, such as `ndm-hold:` and `ndm-upload:`.

## Buckets: names and retention

A bucket is an app's namespace on top of NamedStore: each name (key) in a bucket points to an object ID, and each binding is a retention commitment. On binding, nfs-server pins the object with `bucket:<bucket_id>` as the holder; on unbinding, the pin is withdrawn. When the same object is bound by several buckets, its bytes are still stored only once.

Bucket IDs come in two forms:

- `user/<appid>/<user>/<name>`: a bucket that belongs to a user;
- `zone/<appid>/_/<name>`: a bucket that belongs to the whole Zone.

They are declared in one of two places:

- Apps write them in `service_config_tips.buckets` of `dapp_meta/app.json`, and give the app's quota with `storage_quota_mib`. At installation, control-panel copies these declarations (together with `rdb_instances`) into `spec_config` of the app spec.
- System services have them in the `spec_config.buckets` that the scheduler generates for them.

A bucket is created when it is first used.

There are two types of buckets: `data` buckets bind files and directories, are read as byte streams, and are also exposed through an S3-compatible interface (the object storage API of Amazon S3); `object` buckets bind other objects and are read as object bodies. Each bucket also has a data policy, `data_policy`, by which the system decides how to retain its contents and how to count quota:

| `data_policy` | Use | Retention |
| --- | --- | --- |
| `documents` | Content the user created or explicitly wants to keep | `Recursive` pin; no expiry time allowed |
| `app_data` | Data the app needs to run and that is costly to rebuild | `Recursive` pin |
| `collected` | Content created by others that the user deliberately collected; the source is recorded on binding | `Recursive` pin; no expiry time allowed |
| `ambient` | Content created by others that is nice to have but can be done without; the source is recorded on binding | `Lease`: only the description object is guaranteed to be there; the content can be fetched again from the source |
| `temp` | Intermediate products during processing | `Recursive` pin; must have an expiry time, at most 30 days |
| `cache` | Derived content that can be rebuilt from elsewhere | No pin. NamedStore's background maintenance reclaims unretained objects by last use time; when a bucket exceeds its soft quota, the hourly lifecycle rules unbind the keys that have gone unread the longest |

Reads always use URLs: browsers use `/bucket/v1/<bucket_id>/<key>`, and Agents and the command line use `obj://bucket/<bucket_id>/<key>`. `/bucket/v1` serves content that would execute, such as HTML and scripts, as attachments. A typical write takes two steps: first write the content into NamedStore (by upload or with `BucketClient::put_file`), then bind it to the bucket; content no larger than one chunk (32 MiB) can also be sent with `PUT` directly to `/bucket/v1/<bucket_id>/<key>`, which writes and binds it in one step. nfs-server also provides an S3-compatible interface at `/s3/`, accessed with keys created by `bucket.create_s3_key`.

nfs-server is the only process in the Zone responsible for NamedStore's background maintenance. Its maintenance schedule is as follows:

| Interval | What it does |
| --- | --- |
| Every 30 minutes | Propagates cascading references, refreshes recent-access records, clears expired pins, and, according to the setting `named_store_gc_evict` (on by default), reclaims unretained objects and chunks (at most 100 of each per shard per round, by last use time). While a new reference has not yet reached the shard of the object it protects, nothing is reclaimed |
| Every 10 minutes | Checks that the bucket index and the pins are consistent |
| Daily | Runs one deep consistency check |
| Hourly | Runs the buckets' lifecycle rules |

## DFS: data that needs file system semantics

The name DFS comes from "distributed file system"; in this article it means the file tree that BuckyOS provides for data that needs folder semantics. It is provided by the frame service nfs-server.

nfs-server takes every visible first-level directory under `$BUCKYOS_ROOT/data/` as an export root and offers the file tree `cyfs:///<root>/...`. The protocol path within the Zone is `/nfs/v1`, and the object URL for access by path is `obj://dfs/<path>` (through `/kapi/dfs`). Every request is authenticated with the caller's session token, then authorized by the access control list (ACL) on the path. The file system itself is simply local directories; in addition, nfs-server maintains `filedb.sqlite` in `data/.fsdb/` (virtual nodes, bindings, shares, previews and other information that the local file system cannot express) and an upload staging area.

The main directories:

- `home/<user>/`: the user's files. An app's compatibility data directory is `home/<user>/.local/share/<appid>/`, and an Agent's root directory is `home/<user>/agents/<agent_id>/`.
- `home/<user>/Apps/<App>/<bucket>/`, `home/<user>/Collected/<App>/<bucket>/`: nfs-server projects `data` buckets with the `documents` and `collected` policies as read-only folders. These are not real directories; deleting a file here is the same as unbinding it in the bucket.
- `srv/`: data shared at the Zone level.

When the edition of the installed product is `lite`, nfs-server also shows this computer's own files as a separate area, which is not part of the Zone's data area.

> **Planned:** The distributed file system DCFS is not implemented yet; today `cyfs:///` is the `data/` directory on the node that runs nfs-server. The NamedFileSystem in the cyfs-ndn repository (a design of path metadata `fs_meta` plus NamedStore) is not used by nfs-server.

## Mapping to the runtime directory

| Directory | What it holds |
| --- | --- |
| `data/` | nfs-server's file tree (`home/`, `srv/`); the RDB `user_data` partition (`data/<service>/`, `data/<user>/<appid>/`); `data/cache/` (the RDB `cache` partition and rebuildable caches); `data/var/`; `data/.fsdb/` |
| `storage/` | `named_store.json` and the shards; the RDB `storage` partition; the own storage of app instances (script host apps, Agents) `storage/apps/<runtime_key>/` |
| `local/` | Local machine state: `system_config/`, `kmsg/`, the RDB `local` partition (such as `local/task-manager/`), the public part of certificates `identity/`, `node_daemon/`, etc. |

Whole-machine backup is done by `node_updater export`. It includes `data`, `storage`, `local`, `etc`, `security` and more, and skips caches such as `data/cache` and `local/did_docs`, as well as files that belong only to this machine. So the RDB `cache` partition is not backed up, while the `local` partition (including the data of system-config and kmsg) goes with the whole-machine backup.

## Single OOD and multiple nodes

In a Zone with a single OOD (BuckyOS Desktop is always of this kind), all services are on the same machine, all the directories above are on that machine's disk, and `cyfs:///` maps directly to `data/`.

With multiple nodes, each node has its own `data/`, `storage/` and `local/`, and data follows the instances:

- The scheduler places service instances only on OOD or Server nodes. A service's RDB database files are on the node where the service runs.
- nfs-server has only one instance. The file tree, the bucket index and the NamedStore maintenance are all on the node where it runs.
- Each node has its own NamedStore. System services of type `Kernel` and `KernelService` write to the local node's NamedStore; other processes read and write through nfs-server's proxy, which lands in the NamedStore of the node where nfs-server runs. If a system service is not on the same node as nfs-server, the objects it writes into its local node's NamedStore cannot be bound into buckets (binding requires the object to be in nfs-server's NamedStore), and no process on that node does background reclamation.
- The system-config on each OOD is independent single-machine storage; see "High availability" in [Kernel: system-config](kernel-system-config.md).
- When an instance moves to another node, its data is not migrated automatically.

> **Planned:** Several capabilities that would make data independent of any single node are not yet in place:
>
> - DCFS, a cross-node file system;
> - distributed RDB;
> - placement of NamedStore shards across devices: cyfs-ndn has remote backends and device-aware layouts, but BuckyOS currently configures only local shards;
> - replication of system-config across multiple OODs: the repository has the Raft-based `src/kernel/klog`, but it is not connected to system-config and is not installed with the system.

## Implementation

- `src/kernel/buckyos-api/src/rdb_mgr.rs`: RDB instance configuration, partition directories, connection string expansion and path checks
- `src/kernel/buckyos-api/src/task_mgr.rs`, `task_dispatcher.rs`, `msg_center_client.rs`: default RDB instance declarations of system services
- `src/kernel/scheduler/src/system_config_builder.rs`: the `rdb_instances` and `buckets` declarations of system services
- `src/kernel/buckyos-api/src/app_doc.rs`: `service_config_tips` in the app manifest (`rdb_instances`, `buckets`, `storage_quota_mib`)
- `src/kernel/buckyos-api/src/runtime.rs`: `get_named_store`, `get_local_named_store`, `get_remote_named_store`
- `src/kernel/buckyos-api/src/named_store_client.rs`: `RuntimeNamedStore`, with local and proxy backends
- `src/kernel/buckyos-api/src/bucket_client.rs`: `BucketClient`, bucket URLs, the `bucket-index` instance, `bucket_event_id`
- `src/kernel/buckyos-api/src/nfs_server_client.rs`: nfs-server settings (including `named_store_gc_evict`)
- `src/frame/nfs_server/src/main.rs`, `config.rs`: using `data/` as the root in service mode, discovery of export roots
- `src/frame/nfs_server/src/server.rs`: routes for `/nfs/v1`, `/ndn`, `/ndm/*`, `/bucket/v1`, `/s3`, `/kapi/nfs-server`, `/kapi/dfs`
- `src/frame/nfs_server/src/filedb.rs`, `filedb.sql`: filedb
- `src/frame/nfs_server/src/bucket/`: bucket kRPC, the HTTP data plane, S3, the Files projection, the maintenance loop
- `src/frame/nfs_server/src/ndm/`: uploads, the proxy and holds
- `src/frame/nfs_server/src/obj_provider.rs`: `obj://dfs` and `/kapi/dfs/obj`
- `src/frame/control_panel/src/app_install_deployer.rs`: writing the `rdb_instances` and `buckets` declared by an app into its spec at installation
- `src/kernel/node_daemon/src/app_loader.rs`: the own storage of app instances `storage/apps/<runtime_key>/`
- `src/kernel/buckyos-api/src/app_lifecycle.rs`: app data directories and Agent root directories
- `src/buckyos-kit/src/path.rs` in the buckyos-base repository: conventions for directories such as `data/`, `local/` and `storage/`
- `src/kernel/sys_config_service/src/sled_provider.rs`: system-config's sled storage
- `src/kernel/kmsg/src/sled_msg_queue.rs`: kmsg's storage
- `src/kernel/node_updater/src/backup/scope.rs`: the scope of whole-machine backups
- `src/kernel/node_daemon/src/node_daemon.rs`: starting system-config on the OOD
- `src/kernel/scheduler/src/scheduler.rs`: instances placed only on OOD and Server nodes
- `src/kernel/klog/`, `src/kernel/klog_daemon/`: Raft-based log replication (not connected)
- `src/rootfs/storage/named_store.json`: the default shard configuration of NamedStore
- `src/rootfs/etc/boot_gateway.yaml`: gateway routes for `/ndm`, `/bucket`, `/s3`, `/ndn`, `/nfs/v1`, `/kapi/dfs`
- cyfs-ndn `src/named_store/`: NamedStore, shard layout, pins and GC
- cyfs-ndn `src/bucket_store/`: the bucket index, data policies, lifecycle, snapshots
- cyfs-ndn `src/s3_gateway/`: S3 protocol encoding and decoding

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [Direction for the on-disk data architecture of BuckyOS](<../design/arch/buckyos 数据落盘架构方向.md>)
- [Requirements for improving rdb_mgr data partitions](<../design/arch/rdb_mgr 数据分区改进需求.md>)
- [Design of app object buckets (Bucket)](<../design/arch/应用对象桶 Bucket 设计.md>)
- [Paths in BuckyOS](../design/path_usage.md)
- [Key data in the system](<../design/key data.md>)
