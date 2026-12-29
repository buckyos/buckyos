# 内核：RDB、DFS 与 NamedStore

BuckyOS 要能备份、恢复、在设备之间迁移，前提是系统知道每一份数据是什么、归谁、丢了要不要紧。所以 BuckyOS 不让服务和应用随意在目录里写文件，而是提供几种存储资源：关系数据库（RDB，Relational Database）实例、按对象 ID 存取的 NamedStore、在 NamedStore 之上表达“保留什么”的应用对象桶，以及给确实需要文件夹语义的数据用的文件系统。本文讲数据分几类、各用哪种资源、落在运行时目录的哪里，以及只有一个 OOD（Owner Online Device，承载 system-config 等核心服务的节点）和有多个节点时的差别。读者是要为服务或应用设计持久数据的开发者，和需要理解备份范围的运维人员；读完应能为一项新数据选对去处，并在 `/opt/buckyos/` 下找到它。

## 数据分几类

| 数据 | 用什么存 | 怎样访问 | 落在哪里 |
| --- | --- | --- | --- |
| Zone 配置：用户、设备、服务、权限、调度结果 | system-config（Zone 的 KV 真相源） | kRPC | OOD 的 `local/system_config/` |
| 结构化业务记录 | RDB 实例 | 脚本服务用 `buckyos.openRdb`，Rust 服务用 `rdb_mgr` | 按分区，见下文 |
| 不可变的对象和文件内容 | NamedStore | 对象 ID | `storage/named_store*/` |
| “这些对象我要留着” | 应用对象桶 | nfs-server 的 `bucket.*` 和 `/bucket/v1` | 索引在 `data/nfs-server/bucket-index.db`，内容在 NamedStore |
| 需要文件夹语义的数据：用户文件、Agent 工作目录、兼容旧应用 | nfs-server 提供的文件系统 | `cyfs:///`、`/nfs/v1` | `data/` |
| 必须送达的消息 | kmsg | kRPC | `local/kmsg/` |

身份和密钥（`etc/`、`security/`、`local/identity/`）另有处理方式，见[关键数据与备份恢复](../../sdk/zh_CN/enterprise/backup-and-key-data.md)。kmsg 见[内核流程：kevent 与 kmsg](flow-kevent-kmsg.md)，system-config 见[内核：system-config](kernel-system-config.md)。

给一项新数据选去处，可以按顺序问四个问题：

1. 是要按字段查询的结构化记录吗？是，就用 RDB。表里存对象 ID 或桶里的名字，不存本机路径。
2. 是一个不可变的对象吗（消息、动态、包、快照）？是，就写进 NamedStore，再绑进一个 `object` 类型的桶。
3. 是一段字节吗（上传的文件、图片、产物）？是，就写进 NamedStore，再绑进一个 `data` 类型的桶。
4. 必须有文件系统语义吗（用户文件夹、要被外部程序按路径打开）？是，才用文件系统。

## RDB：系统管理的数据库实例

服务和应用不自己决定 SQLite 文件放在哪里。它们在服务规格或应用清单里声明 `rdb_instances`，Rust 服务用 `rdb_mgr::get_rdb_instance` 按实例名取连接串。原生 Deno 和容器 Worker 调用 [`buckyos.openRdb`](../../sdk/zh_CN/app-script-host.md#按名打开受管数据库) 获取受限句柄，数据库路径只在节点端解析。系统服务的声明写在调度器的 `system_config_builder.rs` 里，存进 system-config 的 `services/<name>/spec`；应用的在 `users/<user>/apps/<appid>/spec`。

一个实例的配置包括：

- `backend`：`sqlite`（默认）或 `postgres`；
- `version` 和 `schema`：每种后端一份建表语句；
- `connection`：连接串，可以不填；
- `partitions`：用哪些分区。

不填 `connection` 时，SQLite 库是 `<分区目录>/<实例名>.db`。自己写连接串时，路径必须从占位符 `$partdata`（或 `$appdata`）展开，不能用绝对路径，也不能用 `../` 跳出分区目录。系统服务选择 Postgres 时必须显式配置连接串。当前脚本应用仅支持 SQLite，不得在清单里写数据库凭据。

分区决定库文件的目录，也决定它的生命周期：

| 分区 | 系统服务 | 应用 | 含义 |
| --- | --- | --- | --- |
| `user_data`（默认） | `data/<appid>/` | `data/<user>/<appid>/` | 用户或 Zone 的数据 |
| `cache` | `data/cache/<appid>/` | `data/cache/@rdb/<user>/<appid>/` | 可以重建的派生数据 |
| `local` | `local/<appid>/` | 不允许 | 本机运行状态，丢了从空库重建 |
| `storage` | `storage/<appid>/` | 不允许 | 内核基础设施的持久数据 |

单节点脚本应用声明 `rdb_upgrade` 后，节点在 `user_data` 的 `.buckyos-rdb/catalog.sqlite` 记录生效部署、候选、写目标和只读来源。原库留在原路径，新副本使用独立标识。应用通过[服务端 SDK](../../sdk/zh_CN/app-script-host.md#让脚本应用迁移受管-sqlite) 访问，不能把该目录用作自定义连接。每个逻辑库同时至多有一份可写副本。Node Updater 在停机备份时也检查已卸载但保留的清单和各版依赖。

空间不足时用 `buckyos app status` 查看迁移进度、未释放的库和保留字节数。可等待已有迁移完成并由节点按保留期清理，或在同一数据卷腾出其他空间，然后重新预检。不要手动移除旧库、日志或清单。已安装实例提示 `required_copy_missing` 时应核对数据卷是否挂载，必要时从同一次停机备份恢复完整实例。

应用的受管缓存和 Deno 的可写缓存目录相互独立。应用负责建表和版本迁移。Node Updater 按安装规格发现用户应用的数据库，在私有副本上恢复 SQLite 日志并检查目录表，不运行应用 SQL。卸载时选择保留会留下该实例的目录，选择删除才清理。

在开发 Zone 上能看到这样的文件：

- `data/msg-center/` 下是 msg-center 的库；
- `data/nfs-server/bucket-index.db` 是桶索引，它本身也是一个 `user_data` 分区的 RDB 实例；
- task-manager 的实例同时声明了 `user_data` 和 `local` 两个分区，库分别在 `data/task-manager/` 和 `local/task-manager/`。

> **规划：** 分布式 RDB 没有实现。`storage` 分区只是为它留出位置；目前所有实例都是本机的 SQLite 文件。

## NamedStore：按对象 ID 存取

命名对象是用内容哈希标识的不可变对象，它的标识叫对象 ID，由内容计算得到，不联网也能验证。NamedStore 按对象 ID 保存两类东西：

- 对象：FileObject、DirObject 和各种结构化对象，正文存在 SQLite 表里；
- chunk：文件内容切成的块，每块存成一个文件。

每个节点的 NamedStore 由 `storage/named_store.json` 描述。默认配置有三个分片 `named_store1`、`named_store2`、`named_store3`，权重相同。写入时用 Maglev 一致性哈希按对象 ID 选分片。每个分片目录里有：

- `named_store.db`：对象、chunk 状态、pin、引用关系；
- `chunks/`：chunk 文件。

chunk 也可以用“本地链接”的方式登记一个已经存在的本地文件，不另外复制一份。本地模型的权重文件就是这样登记的。

不同进程访问 NamedStore 的方式不同：

- 运行时类型为 `Kernel`、`KernelService` 的进程（node-daemon 直接拉起的系统服务，如 msg-center、nfs-server）用 `get_local_named_store` 直接打开本节点的 NamedStore，可以 pin。
- 应用和 Agent 经本机网关访问 nfs-server 的 `/ndm/proxy/v1` 代理，Zone 外的客户端经 Zone 的对外地址访问同一个代理，权限由 nfs-server 判定。浏览器上传走 `/ndm/v1/uploads`（兼容 tus 的分段上传）。

对象 ID 本身不带保留责任，也不带读权限。一个对象能不能留下来，看有没有 pin（保留标记）：

- 每条 pin 记着一个持有者和一个范围。`Recursive` 连同子对象和 chunk 一起保留，`Lease` 只保留自己，`Skeleton` 保留自己并阻止向下级联。
- 没有 pin、没有被别的对象引用、也没有被文件系统引用的对象和 chunk，会被垃圾回收（GC）删除。两者都要在最近一次读写 24 小时之后才会被删，给写入方留出加 pin 的时间。

开发 Zone 上，第一个分片里的 pin 绝大多数的持有者以 `bucket:` 开头，也就是应用对象桶。另有少量 `ndm-hold:`、`ndm-upload:` 等处理期间的短期持有。

## 应用对象桶：名字与保留

应用对象桶（bucket）是应用在 NamedStore 之上的命名空间：桶里每个名字（key）指向一个对象 ID，每一条绑定就是一条保留承诺。绑定时，nfs-server 以 `bucket:<bucket_id>` 为持有者给对象加 pin；解绑时撤销。同一个对象被多个桶绑定，字节也只存一份。

桶 ID 有两种形式：

- `user/<appid>/<user>/<name>`：属于某个用户的桶；
- `zone/<appid>/_/<name>`：属于整个 Zone 的桶。

声明的位置也分两种：

- 应用写在 `dapp_meta/app.json` 的 `service_config_tips.buckets` 里，并用 `storage_quota_mib` 给出应用的配额。安装时，control-panel 把这些声明（连同 `rdb_instances`）复制进应用规格的 `spec_config`。
- 系统服务写在调度器为它生成的 `spec_config.buckets` 里。

桶在第一次使用时创建。

桶有两种类型：`data` 桶绑定文件和目录，按字节流读取，也对 S3（Amazon S3 的对象存储 API）兼容接口开放；`object` 桶绑定其它对象，按对象正文读取。每个桶还有一个数据策略 `data_policy`，系统据此决定怎样保留、怎样计配额：

| `data_policy` | 用途 | 保留方式 |
| --- | --- | --- |
| `documents` | 用户创作或明确要保存的内容 | `Recursive` pin，不允许设过期时间 |
| `app_data` | 应用运行需要、重建代价高的数据 | `Recursive` pin |
| `collected` | 别人创作、用户认真收藏的内容，绑定时记录来源 | `Recursive` pin，不允许设过期时间 |
| `ambient` | 别人创作、有了更好但没有也行的内容，绑定时记录来源 | `Lease`，只保证描述对象在，内容可以从来源再取 |
| `temp` | 处理期间的中间产物 | `Recursive` pin，必须有过期时间，最长 30 天 |
| `cache` | 能从别处重建的派生物 | 不 pin。NamedStore 的后台维护按最近使用时间回收没有保留的对象；桶超过软配额时，每小时的生命周期规则会解绑最久没读的键 |

读取一律用 URL：浏览器用 `/bucket/v1/<bucket_id>/<key>`，Agent 和命令行用 `obj://bucket/<bucket_id>/<key>`。`/bucket/v1` 把 HTML、脚本这类会执行的内容当作附件下发。一般的写入分两步：先把内容写进 NamedStore（上传或 `BucketClient::put_file`），再绑定到桶；不超过一个 chunk（32 MiB）的内容也可以直接 `PUT` 到 `/bucket/v1/<bucket_id>/<key>`，一步写入并绑定。nfs-server 还在 `/s3/` 提供 S3 兼容接口，用 `bucket.create_s3_key` 创建的密钥访问。

nfs-server 是 Zone 里唯一负责 NamedStore 后台维护的进程，它的维护周期如下：

| 周期 | 做什么 |
| --- | --- |
| 每 30 分钟 | 投递级联引用、刷新最近访问记录、清理到期的 pin，并按设置 `named_store_gc_evict`（默认开）回收没有保留的对象和 chunk（每个分片每轮最多各 100 个，按最近使用时间）。只要还有新增的引用没送到子对象所在的分片，就先不回收 |
| 每 10 分钟 | 核对桶索引和 pin 是否一致 |
| 每天 | 深度核对一次 |
| 每小时 | 执行桶的生命周期规则 |

## DFS：需要文件系统语义的数据

DFS 这个名字取自分布式文件系统（Distributed File System），在本文里指 BuckyOS 给需要文件夹语义的数据提供的那棵文件树。它由框架服务 nfs-server 提供。

nfs-server 把 `$BUCKYOS_ROOT/data/` 下每个可见的一级目录作为一个导出根，对外提供 `cyfs:///<root>/...` 这棵文件树。Zone 内的协议路径是 `/nfs/v1`，按路径访问的对象 URL 是 `obj://dfs/<path>`（经 `/kapi/dfs`）。每个请求都用调用方的会话令牌认证，再按路径上的访问控制列表（ACL）授权。应用默认不能用自己的身份读这棵树，除非用户在系统文件选择框里让它限时读某个目录，见[产品契约 §11.4](../../product/bucky_file/nfs_server.md#114-应用以自己的身份读目录)。文件系统本身就是本机目录；nfs-server 另在 `data/.fsdb/` 里维护 `filedb.sqlite`（虚拟节点、绑定、分享、预览、评分等本机文件系统表达不了的信息）和上传暂存区。

主要的目录：

- `home/<user>/`：用户的文件。应用的兼容数据目录是 `home/<user>/.local/share/<appid>/`，Agent 的根目录是 `home/<user>/agents/<agent_id>/`。
- `home/<user>/Apps/<App>/<bucket>/`、`home/<user>/Collected/<App>/<bucket>/`：nfs-server 把 `documents`、`collected` 档的 `data` 桶只读投影成文件夹。这不是真实目录，在这里删除文件等于在桶里解绑，只解绑确认删除时看到的版本，期间新写入的内容保留。
- `srv/`：Zone 级的共享数据。

已安装产品的版本（edition）是 `lite` 时，nfs-server 还把这台电脑自己的文件作为一个单独的区域显示，这部分不在 Zone 数据区里。

目前 nfs-server 直接访问本机文件系统。文件协议 NFSP 的变化推送（`watch.sse`）是可选能力，这个后端不提供：客户端靠重新列目录发现变化。其他程序可以绕过服务端改写文件，应用也不能靠父目录的版本号判断整棵树是否变化。

> **规划：** 完整的分布式文件系统（DCFS）将接入 CYFS 的 NamedFileSystem，由 `fs_meta` 管理可变的文件树，NamedStore 保存不可变的文件和目录对象。
>
> 让应用在用户已有的文件上快速建立内容库，是自研 CYFS 的核心目标之一。以 Luz 相册为例，首次建库可以遍历已发布的目录对象，直接取得照片的文件对象 ID，复用已处理过的结果。新照片加入后，Watch 提醒相册核对最新快照。相册比较新旧根目录的对象 ID，只展开变化的子树。即使离线期间错过多次通知，恢复后也能直接核对最新版本。

## 和运行时目录的对应

| 目录 | 放什么 |
| --- | --- |
| `data/` | nfs-server 的文件树（`home/`、`srv/`）；RDB `user_data` 分区（`data/<service>/`、`data/<user>/<appid>/`）；`data/cache/`（RDB `cache` 分区和可重建的缓存）；`data/var/`；`data/.fsdb/` |
| `storage/` | `named_store.json` 和各分片；RDB `storage` 分区；应用实例（脚本应用、Agent）自己的存储 `storage/apps/<runtime_key>/` |
| `local/` | 本机状态：`system_config/`、`kmsg/`、RDB `local` 分区（如 `local/task-manager/`）、证书公开部分 `identity/`、`node_daemon/` 等 |

整机备份由 `node_updater export` 完成。它包含 `data`、`storage`、`local`、`etc`、`security` 等，跳过 `data/cache`、`local/did_docs` 这类缓存，以及只属于这台机器的文件。所以 RDB 的 `cache` 分区不进备份，`local` 分区（包括 system-config 和 kmsg 的数据）随整机备份走。

## 单 OOD 与多节点

单 OOD 的 Zone（BuckyOS Desktop 始终是这种）里，所有服务都在同一台机器上，上面的目录都在这台机器的磁盘上，`cyfs:///` 直接对应 `data/`。

多节点时，每个节点有自己的一套 `data/`、`storage/`、`local/`，数据跟着实例走：

- 调度器只把服务实例放在 OOD 或 Server 类节点上。一个服务的 RDB 库文件在它运行的那个节点上。
- nfs-server 只有一个实例。文件树、桶索引和 NamedStore 的维护都在它所在的节点上。
- 每个节点有自己的 NamedStore。`Kernel`、`KernelService` 类型的系统服务写的是本节点的 NamedStore；其它进程经 nfs-server 的代理读写，落在 nfs-server 所在节点的 NamedStore。系统服务如果不和 nfs-server 在同一个节点上，它写进本节点的对象不能绑进桶（绑定要求对象在 nfs-server 的 NamedStore 里），这个节点上也没有进程做后台回收。
- 每个 OOD 上的 system-config 是独立的单机存储，见 [内核：system-config](kernel-system-config.md) 的“高可用”。
- 实例换到别的节点时，数据不会自动迁移。

> **规划：** 让数据不依赖某一个节点的几项能力都还没有接入：
>
> - 跨节点的文件系统 DCFS；
> - 分布式 RDB；
> - NamedStore 跨设备的分片放置：cyfs-ndn 里有远端后端和带设备的布局，但 BuckyOS 目前只配置本机分片；
> - 多个 OOD 之间 system-config 的复制：仓库里有基于 Raft 的 `src/kernel/klog`，没有接入 system-config，也不随系统安装。

## 对应实现

- `src/kernel/buckyos-api/src/app_upgrade/catalog.rs` 管理节点端的副本清单。

- `src/kernel/buckyos-api/src/rdb_mgr.rs`、`src/kernel/buckyos-api/src/rdb_mgr/app.rs`：RDB 实例配置、分区目录、连接串展开与路径检查
- `src/kernel/node_daemon/src/app_rdb/`、`src/kernel/node_updater/src/readers/sql.rs`：脚本应用的数据库访问和升级检查
- `src/kernel/buckyos-api/src/task_mgr.rs`、`task_dispatcher.rs`、`msg_center_client.rs`：系统服务的默认 RDB 实例声明
- `src/kernel/scheduler/src/system_config_builder.rs`：系统服务的 `rdb_instances` 与 `buckets` 声明
- `src/kernel/buckyos-api/src/app_doc.rs`：应用清单里的 `service_config_tips`（`rdb_instances`、`buckets`、`storage_quota_mib`）
- `src/kernel/buckyos-api/src/runtime.rs`：`get_named_store`、`get_local_named_store`、`get_remote_named_store`
- `src/kernel/buckyos-api/src/named_store_client.rs`：`RuntimeNamedStore`，本地与代理两种后端
- `src/kernel/buckyos-api/src/bucket_client.rs`：`BucketClient`、桶 URL、`bucket-index` 实例、桶键提醒的报文
- `src/kernel/buckyos-api/src/nfs_server_client.rs`：nfs-server 设置（含 `named_store_gc_evict`）
- `src/frame/nfs_server/src/main.rs`、`config.rs`：服务模式下以 `data/` 为根、导出根的发现
- `src/frame/nfs_server/src/server.rs`：`/nfs/v1`、`/ndn`、`/ndm/*`、`/bucket/v1`、`/s3`、`/kapi/nfs-server`、`/kapi/dfs` 路由
- `src/frame/nfs_server/src/revision.rs` 和 `src/frame/nfs_server/src/reconciler.rs`：目录版本和后台扫描
- `src/frame/nfs_server/src/filedb.rs`、`filedb.sql`：filedb
- `src/frame/nfs_server/src/bucket/`：桶的 kRPC、HTTP 数据面、S3、Files 投影、维护循环
- `src/frame/nfs_server/src/ndm/`：上传、代理与持有
- `src/frame/nfs_server/src/obj_provider.rs`：`obj://dfs` 与 `/kapi/dfs/obj`
- `src/frame/control_panel/src/app_install_deployer.rs`：安装时把应用声明的 `rdb_instances`、`buckets` 写进规格
- `src/kernel/node_daemon/src/app_loader.rs`：应用实例自己的存储 `storage/apps/<runtime_key>/`
- `src/kernel/buckyos-api/src/app_lifecycle.rs`：应用数据目录与 Agent 根目录
- buckyos-base 仓库 `src/buckyos-kit/src/path.rs`：`data/`、`local/`、`storage/` 等目录的约定
- `src/kernel/sys_config_service/src/sled_provider.rs`：system-config 的 sled 存储
- `src/kernel/kmsg/src/sled_msg_queue.rs`：kmsg 的存储
- `src/kernel/node_updater/src/backup/scope.rs`：整机备份的范围
- `src/kernel/node_daemon/src/node_daemon.rs`：OOD 上启动 system-config
- `src/kernel/scheduler/src/scheduler.rs`：实例只放在 OOD 和 Server 节点
- `src/kernel/klog/`、`src/kernel/klog_daemon/`：基于 Raft 的日志复制（未接入）
- `src/rootfs/storage/named_store.json`：NamedStore 默认分片配置
- `src/rootfs/etc/boot_gateway.yaml`：`/ndm`、`/bucket`、`/s3`、`/ndn`、`/nfs/v1`、`/kapi/dfs` 的网关路由
- cyfs-ndn `src/named_store/`：NamedStore、分片布局、pin 与 GC
- cyfs-ndn `src/bucket_store/`：桶索引、数据策略、生命周期、快照
- cyfs-ndn `src/s3_gateway/`：S3 协议编解码

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [BuckyOS 数据落盘架构方向](<../../design/arch/buckyos 数据落盘架构方向.md>)
- [rdb_mgr 数据分区改进需求](<../../design/arch/rdb_mgr 数据分区改进需求.md>)
- [应用对象桶 Bucket 设计](<../../design/arch/应用对象桶 Bucket 设计.md>)
- [BuckyOS 里的 Path](../../design/path_usage.md)
- [系统里的关键数据](<../../design/key data.md>)
