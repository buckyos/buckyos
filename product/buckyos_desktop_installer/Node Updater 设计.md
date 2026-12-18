# BuckyOS Desktop · Node Updater 设计

**Node Updater 只适用于 BuckyOS Desktop（单机版）。** 单机版没有 etcd。System Config 使用本机的 sled 键值库，所有 RDB 实例均使用本机 SQLite 数据库。

Node Updater 以独立 Rust 程序随 Desktop 安装包交付。在线和离线安装包均采用**方案 B：先迁移数据，再覆盖程序文件**。停服后，目标版本的 Node Updater 在临时工作目录准备并校验各模块的迁移结果。全部通过后才统一提交到正式数据区（apply）。安装程序在提交成功后替换程序文件并启动新版 BuckyOS。

## 一、已确定的设计

### 1. 为什么桌面版需要独立的升级入口

BuckyOS 已经有基于 Repo 的分布式升级机制。在运行中的系统里，每个节点的 Node Daemon 根据 Consistent Config 中保存的标签、所管理的 PIKG 版本和实际运行版本判断是否需要升级。这套机制支持在指定节点升级指定的 PIKG 或二进制文件。

桌面场景还有两个问题。其一，传统部署由运维人员编排升级，在 System Config 里设置目标。普通桌面用户需要由安装程序代办整个升级过程。其二，Node Daemon 能升级它管理的服务，自身的二进制也需要一个外部程序替换。

0.7 / Beta 2.2 的 Desktop 安装包在本机部署整套 BuckyOS。从用户角度，可以把它当作 PC 上的一项系统服务。现有桌面安装包已经能停止服务、覆盖程序文件、重新启动服务。利用这个停机窗口，安装程序可以一并替换 Node Daemon，并在启动前取得 Node Updater 的迁移结果。

多节点部署的分布式升级另有规划，0.8.0 / Beta 3 处理多节点编排、镜像、ext tools 和 export 的升级，以及允许部分升级、强制升级和升级期间持续提供服务的条件。

### 2. 安装程序与 Node Updater 的职责

在线和离线安装包遵循同一条规则。安装程序可以替换随包发布的程序文件和程序自带的配置。遇到持久化的系统配置，按**存在即跳过**处理。即使新安装包带有更新的默认值，也要把已有配置交给 Node Updater 处理。

| 对象 | 安装程序 | Node Updater |
| --- | --- | --- |
| 程序文件、Node Daemon 二进制、随程序发布的配置 | 按安装包内容部署或替换 | 数据迁移范围之外 |
| 持久化的系统配置 | 配置缺失时执行 seed config，已有配置跳过 | 读取已有配置的 schema，按需迁移 |
| 服务数据和用户的应用数据（AppData） | 覆盖安装时保留 | 按模块检查 schema，处理需要转换的部分 |
| 用户自己的文件，如 home 中的文档 | 保留原文件 | 迁移和备份范围之外 |

安装程序调用**目标安装包自带的 Node Updater**，并根据其结果决定是否继续。Node Updater 读取已安装的 BuckyOS 发布版本，以自身所属的发布版本为目标。它支持向上迁移已有数据。数据格式高于自身读取能力时，返回失败。

**在线安装脚本默认可交互，只有显式传入 `--silent` 才进入静默模式。** 普通安装遇到需确认的事项时由用户选择继续或取消。静默安装将该模式传给预检、安装 hook 和 `node_updater`，即使从终端启动也全程无需应答。定时任务须显式传入 `--silent`。

#### 覆盖安装执行顺序（方案 B）

1. 安装程序从目标安装包单独解压 `node_updater`。如目标版本启用了最低 SDK 限制，先完成第 7 节的应用兼容性检查。静默安装在任何环节遇到需要用户确认的情况，都记录原因并以非零状态结束本次安装。停服前退出时，旧服务继续运行。
2. 安装程序停止 BuckyOS，包括 Node Daemon，再运行刚解压的 `node_updater`。
3. Node Updater 按第 3、4 节准备结果并执行最终 apply。返回失败时，安装程序中止覆盖，并根据第 6 节的数据状态决定能否恢复旧服务。
4. 收到成功结果后，安装程序替换程序文件，包括 Node Daemon。部署完成后启动新版 BuckyOS。如果覆盖程序文件时出错，保留已提交的数据并保持停服。交互安装提示重跑同一构建，静默安装记录该构建供下次续装。重跑仍从原包解压并执行 `node_updater`，验证目标 schema 已生效后跳过重复迁移，完成程序覆盖再启动服务。

此前讨论的方案 A 顺序为停服、覆盖程序、迁移数据、启动新版。该顺序下，迁移失败时还需要恢复旧程序文件。方案 B 将这次覆盖放在迁移成功之后，省去了这一步回滚。

### 3. 按依赖关系和持久化 schema 执行迁移

Node Updater 提供统一入口，模块开发者声明数据之间的依赖。对于直接管理的数据区，先准备底层数据的转换结果，再处理依赖它的上层数据。对于托管在系统服务里的应用状态，底层先提供旧数据，上层模块根据业务含义生成修改动作，由拥有该数据的系统服务迁移组件合并。每一步都要能从持久化数据区取得实际的源 schema 版本，再与目标模块使用的 schema 比较。BuckyOS 发布版本用于识别起点和目标，同一发布跨度内，各模块可以有不同的迁移需求。

- **schema 相同就跳过。** 例如，新旧 BuckyOS 中 Message Center 的数据都是 schema 7，本次覆盖安装可以直接保留该数据区。
- **需要转换时，由模块提供确定的转换逻辑。** 例如，新 schema 增加必填字段，迁移程序要根据业务含义为旧记录补值。数据结构有变化时，迁移程序读出旧结构，写成目标结构。
- **模块已兼容的格式可以继续保留。** 例如，消息服务能读取不同客户端版本的 Message Object，并允许按收到时的格式持久化。已有消息可以继续由服务读取，升级时无需逐条重写。

**所有模块共用一次最终 apply。** 准备阶段只读正式数据，各模块在本次升级的临时工作目录生成新数据或待执行的变更清单，以及对应的目标 schema 标记。依赖模块需要使用前一步的新数据时，从工作目录读取。只有所有模块都通过校验且已无待确认项，Node Updater 才将结果应用到正式数据区。每个数据区的新数据与 schema 标记一起生效。

#### 各模块的 data reader

每个模块将自己的 data reader 实现为 Rust 库，在同一个库内维护当前格式和该模块支持的旧 schema 的读取代码。Node Updater 在构建时直接链接各模块的 reader，复用模块的 Rust 库写入当前格式。模块负责人维护业务数据的读取与转换，Node Updater 负责调度并汇总结果。

所有模块的 reader 集中登记在同一个注册文件里。每项登记要能定位模块、reader 库和相关源文件，供后续 schema 审计使用。

#### System Config 中的应用配置如何离线迁移

Desktop 的 System Config 将应用配置和系统内核配置保存在本机 `$BUCKYOS_ROOT/local/system_config` 的 sled 键值库中。覆盖安装停服后，Node Updater 按以下顺序从该目录读取并迁移配置。

1. **导出旧配置。** Node Updater 通过 System Config 的迁移组件直接读取旧版持久化数据，导出同一份配置快照（dump）。各模块从快照中读取自己管理的 key 及其对应的 JSON 值。
2. **由各模块生成修改动作。** 每个模块根据自己配置的源 schema 和目标 schema，返回需要执行的操作列表（OP list）。例如，某个应用要为配置增加必填字段，就根据旧 JSON 算出新值，并返回对该 key 的更新操作。操作沿用 System Config 已有的事务语义。生成列表期间，各模块看到的都是升级前的值。
3. **暂存合并后的配置变更。** System Config 迁移组件将各模块的操作与内核配置变更、目标 schema 标记合并，在临时工作目录的数据库副本上用一个事务写入并校验。只有全部数据区准备成功，最终 apply 才将这份已验证的配置库切换为正式数据。

其他由系统服务托管的应用状态也遵循这个分工。服务提供旧数据，依赖该服务的模块生成业务变更，由服务迁移组件合并后交给最终 apply。

### 4. 备份、迁移和失败恢复

1. **准备失败。** 先准备系统配置，再准备服务和应用数据。任何转换、校验失败，或静默运行时发现需要用户决定，均丢弃本次暂存结果。此时所有正式数据和 schema 标记仍是原值。
2. **最终 apply 失败或中断。** 首次写入正式数据前，为本次涉及的数据区保留可恢复的旧数据，并持久记录目标构建、参与的数据区及提交进度。跨库或跨文件系统提交期间保持停服。某一数据区写入失败时，恢复本次已经写入的部分并校验旧数据。断电重跑时先核对持久记录和各数据区的实际状态，恢复期间保留所需备份与暂存结果。只有所有目标数据和标记均已落盘，才记录 apply 完成并返回成功。用户个人文件始终在迁移范围之外。

**提交记录的目录。** 锁和提交记录放在 `$BUCKYOS_ROOT/.node-updater/`（Unix 上 0700）。macOS 上有两种身份使用它：安装器以 root 运行 migrate，客户端以桌面用户运行第 8 节的命令，而 `service register` 会把整个安装目录交给桌面用户。因此进程只接受属于自己的目录；以 root 运行时，还接受属于安装目录属主的目录。

数据回滚用于最终 apply 已开始写入但未能完成的情况。整批数据已提交、随后覆盖程序文件出错时，按第 2 节重跑同一版本的安装包，继续完成目标版本的部署。

### 5. 模块负责人和发版流程

模块在创建持久化状态时，必须把实际采用的 schema 版本写入数据区。格式发生变化时，模块负责人要同步维护版本标记。如果新格式仍被标成旧 schema，Node Updater 可能选错转换逻辑，甚至损坏数据。

每次正式发布前，各模块负责人核对本模块的持久化 schema。发生变化时，确认模块能否自行读取历史数据。需要离线迁移时，由熟悉业务的模块负责人提供对应的转换。内部测试期间出现、从未正式发布的格式不计入历史兼容范围（基线见第 6 节）。

**发布记录不另外维护文档。** 每个正式发布包里的 `bin/node-updater/release.json`（`node_updater --identity` 的输出：构建号、各 reader 的 schema、依赖仓库的提交、review 信息）加上该版本 tag 上的 `readers.toml`，就是“BuckyOS 发布版本 → 各模块 schema”的记录。

**基线（ver0）之后改落盘格式的规则：**

- 改结构必须同时升版本标记。同一个版本号下不改结构，加表、加列、加必填字段都算。
- 旧格式只由 `node_updater` 的 reader 转换。服务打开数据时只接受当前版本：不在启动时自行升级，不把读不懂的数据当作不存在，不用默认值顶替缺失的必填内容。
- 同一个变更里更新 `readers.toml` 的 `schema`，并给 reader 加上从上一个正式发布版本转换的代码和测试，再在 `backup/inspect.rs` 的 `modules()` 里加恢复分支（下面第 2 步）。

审计不依赖 Git commit hook，按以下步骤进行：

1. 业务照常提交代码。
2. 定期 review `readers.toml`，每周版本前必须 review 一次。在仓库根目录运行 `python3 .github/scripts/audit-node-readers.py`，列出本仓和各依赖仓库自上次 review 以来动过的已登记格式。再对照上一个正式发布版本 tag 上的 `readers.toml`：`schema` 一栏变了的 reader 必须有从那个版本转换的代码，否则用户的覆盖安装会被拒绝。除了转换代码，还要在 `backup/inspect.rs` 的 `modules()` 里给它加恢复分支：备份清单里是那个版本的 `schema` 串时返回 `convert`。没有这个分支，那个版本导出的备份恢复时会被拒绝。`tests/released/` 下每个正式版有一份清单夹具（`<版本>-schemas.json`，从该版本 tag 上的 `readers.toml` 生成，不手写），测试检查每一份里 `schema` 不同的 reader 都会被转换；每发一个正式版，往这个目录加一份。
3. 脚本只看已登记的文件，review 还要找出新的持久化数据：新增的 system-config key、数据库和表、节点本地文件。有新数据时补登记，确认它带有版本标记。
4. 无论有没有改动，review 后都更新 `readers.toml`。有改动时，继续完成 Node Updater 的开发和测试。
5. 同时核对备份与恢复（第 8 节）：新增的持久化数据是否落在导出范围内（`backup/scope.rs`）；是否新增了持久化的绝对路径或宿主信息（要补导入转换，登记 `convert`）；是否新增了对外发布的地址（要进验收清单）；是否新增了往数据区写文件的入口（新名字要过 [path_usage.md](../../doc/path_usage.md) 的文件名规则）。

| `readers.toml` 字段 | 含义 |
| --- | --- |
| `[review].commit` | 本次 review 覆盖到的 buckyos 提交，即 reader 所依据的仓库版本（完整 SHA） |
| `[review].date` | 本次 review 的日期 |
| `[review].changed` | 最近一次改动登记或 reader 代码的 review 日期。本次没有改动时保留原值 |
| `[review].conclusion` | review 结论，没有改动也要写明 |
| `[audited_sources]` | 各依赖仓库已核对到的提交（完整 SHA） |
| `[[reader]].schema` | 这份数据的格式版本。只写版本，不写说明：它会写进每一份备份的清单，恢复时逐字比较，改一下措辞，已发布版本的备份就恢复不了。“从哪个版本转换”“新版本包含什么”写在该 reader 上方的注释里 |
| `[[reader]].convert` | 可选。恢复到另一个目录或宿主系统时，这份数据的导入转换（`backup/convert.rs` 里的函数名，见第 8 节） |

`[review]` 从 ver0 起记录正式的复核。ver0 之前的记录是 Node Updater 开发期间的试运行，不保留。

构建时检查这些字段，并在依赖仓库解析到的提交与登记不同时给出警告。`commit`、`date`、`changed` 随 `node_updater --identity` 输出，写入发布包的 `release.json`。

### 6. 返回值与历史兼容

**ver0 是基线。** 第一个公开发布的版本 0.7.0（beta2.2）记为 ver0，`readers.toml` 在 ver0 登记的格式就是 Node Updater 支持的最早格式。ver0 之前的构建（内部测试、开发环境）写下的数据不算历史版本：`node_updater` 不转换，返回 `unsupported_schema`，用户需要卸载旧版本再安装正式发布版。ver0 的 `node_updater` 里没有任何转换，reader 只校验，也不会向用户提问。从 ver0 之后的第一个版本起，reader 按实际发布过的 schema 补充读取和转换。

**整个安装是否早于 ver0** 不靠逐个格式判断：ver0 起 `system/buckyos_info` 的 `schema_version` 是 2（之前的构建写 1）。已激活的 Zone 没有这条记录或版本不是 2，kernel-config reader 在读其他模块的数据之前就返回 `unsupported_schema`，所以开发期写下的、结构上看不出差别的数据（比如同一个版本号下后加的字段）也会被拒绝。未激活的节点没有 system-config，只校验节点本地的文件。

下表是 `node_updater` 返回给安装程序的结果。

| 迁移结果 | 返回信息 | 安装程序的动作 |
| --- | --- | --- |
| 成功（`success`） | 最终 apply 已完成，或确认所有模块本来就满足目标格式。 | 继续覆盖程序文件。 |
| schema 不受支持（`unsupported_schema`） | 返回模块、数据区和原因。覆盖安装（`migrate`）时带 `advice`：`uninstall_pre_release` 表示数据早于 ver0，用户要卸载旧版本再安装正式发布版；`upgrade_buckyos` 表示数据由更新的 BuckyOS 写入（`system/buckyos_info` 或安装回执里的构建比本包新）。对应的提示句同时写到标准错误。将来启用最低支持范围后，过旧时还要返回仍可读取该数据的最新过渡安装包版本。 | 中止覆盖，显示不兼容原因和 `advice` 对应的提示。有过渡版本时，向用户指出应先使用哪个 BuckyOS 安装包。 |
| 迁移失败（`migration_failed`） | 返回失败步骤和原因。模块内出错时附上模块名。 | 中止覆盖，报告失败。 |

两类失败结果都应说明失败阶段和正式数据状态。准备阶段遇到需要确认的情况时，静默运行返回 `migration_failed` 并给出原因。准备失败返回“未改动”，最终 apply 出错按实际状态报告“未改动”“已回滚”或“恢复未完成”。已停服时，只有正式数据未改动或已回滚且旧版可读，才可以重新启动旧版。恢复未完成或无法确认提交状态时保持停服。

随着正式版本发布，reader 按实际发布过的 schema 积累兼容能力。即使按周发布 BuckyOS，只要某个模块的 schema 沿用多个版本，该模块就可以共用已有处理逻辑。

长期设计允许按组件设置最低支持的 schema。启用下限后，遇到过旧的数据时，Node Updater 应返回失败，指出受影响的组件及其 schema，并给出**仍能读取该 schema、可用于下一步升级的最新 BuckyOS 安装包版本**。各代安装包支持的范围需要相互衔接。

例如，某组件当前使用 schema 70，能直接从 schema 50 升级。用户的数据仍是 schema 10。如果某个历史安装包能读取 10 并写成 50，用户就先运行该安装包，再运行当前安装包，完成 **10 → 50 → 70**。这里的数字是组件的 schema 版本，返回给用户的过渡版本应是可识别的 BuckyOS 发布版本。

### 7. SDK 兼容性与已安装应用

BuckyOS 发布新版 SDK 时，默认向下兼容。例如，基于 SDK 100 开发的应用，在系统升级到 SDK 120 后仍能加载和运行。只有某次发布确实要停用旧 API 时，才由发布工具为该版本明确指定允许加载应用的最低 SDK 版本。

若目标发布版本启用了该限制，安装程序在停服前检查已安装应用。若有应用使用的 SDK 低于下限，交互安装列出升级后将无法加载的应用和原因，由用户确认或取消。静默安装将同一清单写入日志并退出，旧服务继续运行。升级完成后，新系统在加载应用时执行同一条最低版本规则。

### 8. 导出与导入（备份与恢复）

客户端（BuckyOS APP）的“备份与恢复”和命令行都调用 `node_updater` 的六个子命令：`status`、`export`、`inspect`、`import`、`reset`、`verify`。任务书与 owner 的裁决见 [notepads/buckyos-app-backup-restore-todo.md](../../notepads/buckyos-app-backup-restore-todo.md)，代码在 `src/kernel/node_updater/src/backup/`。

**定位。** 导入 = 把备份放进空节点，再跑一次本节的 migrate。旧版本导出的数据由 migrate 转换，“更安全的覆盖安装”由此成立。新写的只是“换了地方”的转换：安装目录、宿主系统不同。

**格式。** 一次导出在用户选的目录下新建 `BuckyOS-Backup-<Zone 主机名>-<UTC 时间>/`：

| 文件 | 内容 |
| --- | --- |
| `backup.json` | 清单（`buckyos.backup.v1`），最后原子写入；它存在且 `state = complete` 才是一份备份。归属（owner、Zone、设备）是 `payload/etc/node_identity.json` 的摘要，两者不一致即无效。`level`：`full`，或重置前自动做的 `identity` |
| `index/files.jsonl` | 每个文件、目录、链接一行：相对路径（`/`）、类型、大小、sha256、mode、属主名、mtime（纳秒）、链接目标。恢复只认索引，不靠列目录 |
| `payload/` | 按 `<root>` 相对路径存放的数据；安全目录（可能在 `<root>` 外）统一放在 `payload/security/`。不改名、不转义，不建真的链接 |
| `verify/checklist.json` | 恢复后的验收清单：分享链接、Public、`/ndn/`、HomeStation、AIWS 发布的地址和预期（`buckyos_api::backup_checklist`） |

备份不加密，是普通文件夹，可以交给别的工具继续处理：恢复不依赖其中文件的权限、属主和时间，逐个文件按摘要核对。

**范围**（`backup/scope.rs`）。顶层取 `data/`、`storage/`、`var/`、`bin/applist.json`、`local/`、`etc/`、安全目录。不取：程序文件（构建时从 `bucky_project.yaml` 的 `apps.buckyos.modules` 生成）；这台电脑和这次安装的文件（`etc/machine.json`、`product.json`、`product-profiles/`、`desktop_runtime.json`、`container-runtime`、`cyfs_gateway/`、`devenv.json`、安装与恢复记录、`local/node_daemon/com.buckyos.runtime.plist`、`paios_images_state.json`）；缓存和运行状态（`data/cache/`、`local/did_docs/`、`local/app_native/`、执行器记录 `local/node_daemon/executor/`、本地模型的部署与进程记录 `local/model_runtime/`、`local/node_daemon/finder_cache.json`、压缩包浏览的解压缓存 `data/.fsdb/archive/`、在途登录 `data/var/control-panel/oauth.sqlite`、`root_pkg_env/`、`node_daemon.lock`、`run.plist`、`desktop_status.json`、网关的 `config_cache` 与 `*_saved.json`、各 AgentRoot 的 `.cache/`、`etc/cross_zone_socks*.json`、SQLite 的 `-shm`）。`storage/named_store.json` 指到 `<root>` 外的 store 放进 `payload/storage/<store_id>/`，导入时改成相对路径。应用实例卷不导出，由 node_daemon 重新部署。

**导出。** 取锁 → 停服或确认已停（只看本安装：可执行文件在 `<root>` 下的进程、挂载了 `<root>` 的容器；Windows 上装在 `<root>\BuckyOSApp` 的 BuckyOS App 是客户端，不算也不停。Windows 停服除按进程名外，也结束 `<root>` 下的其余进程，如脚本应用的 deno）→ 用本版本的 reader 校验一遍（`readers::prepare`，结果丢弃）→ 遍历范围，每个名字按 [path_usage.md](../../doc/path_usage.md) 的文件名规则 R1–R7 检查（不合规返回 `unportable_names`）→ 查空间和文件系统（FAT32 放不下 4 GiB 的文件）→ 边读边算摘要复制，记下每个源文件的大小和 mtime → 离线生成验收清单 → 回读校验 → 确认服务一直没起来、源数据没变（否则 `source_changed`）→ 写 `backup.json` → 对新备份自检。中途重启、取消、有人启动了服务，都没有 `backup.json`，从头再导；不拦 BuckyOS 启动。`--dry-run` 只做取锁和遍历，不要求停服。`--no-validate` 跳过校验和名字检查，清单记 `validated: false`。Linux 上要以 root 运行（数据区里有 root 的 0700 目录）。

**检测（inspect）。** 校验清单、索引摘要、归属与 payload 一致、Zone 文档由 owner 签名；逐模块比较 reader schema（相同为 `same`，源版本不比本机新且只需迁移 AiWorkspace v1 设置或 AICC 11 的库时为 `convert`，其余差异为 `unsupported`）；以 `payload/` 为根干跑 reader（数据里的绝对路径按“源 root → payload”换算）；带 `--root` 时比较网络（`web3_bridge.bns`、`bns_host` 必须相同）、列出要做的转换和本机版本类型运行不了的应用（只是告知）、本机放不下的名字（Windows：R1–R4、R7；macOS：R1、R5、R7；Linux：R1、R5）。`--deep` 重算每个文件的摘要。`restorable` 只说这份备份能不能恢复到这个节点上；本机已激活时（`local.state`）要先重置。

**导入。** 只进空节点（没有身份、system-config、`start_config`、用户目录和 named store 对象），只有 owner 能恢复：`--owner-proof` 是客户端用 owner 密钥签的 `buckyos.backup.restore` JWT（`backup_id`、`zone_did`、`owner_did`，有效期不超过 10 分钟），用备份里的 owner 公钥验。步骤：写导入记录 `.node-updater/restore.json` → 清数据区 → 按索引复制（数据在前，`local/`、`etc/`、安全目录在后，`etc/node_identity.json` 留到最后）并核对摘要 → 补回缺少的安装默认文件 → 导入转换 → migrate → 写 `etc/node_identity.json` 和 `etc/.last-buckyos-restore.json` → 删除导入记录。失败或取消就回到空节点（`recovery = rolled_back`）；进程被杀时节点以未激活状态启动，`status` 报告 `pending = restore`，再次导入先清回空节点。属主与权限：Unix 来源保留 mode，host 账号的文件交给本机同名账号，安全目录一律 0700 / 0600；Windows 继承父目录。

**换版本类型时重签设备文档。** 节点能不能跑容器写在 owner 激活时签的设备文档里（`support_container`），调度器按它放置应用。备份恢复到另一种版本类型（full ↔ Lite）时，`inspect` 在结果的 `device_doc` 里给出要重签的设备文档（只改 `support_container` 和 `iat`），客户端用 owner 密钥与恢复证明一起签名，经 `import --device-doc <文件>` 交给 node_updater；它用备份里的 owner 公钥验签、确认只改了这两项，写入 `local/identity/<设备>/device_doc.jwt`、`did.json` 和 `security/start_config.json` 的 `device_doc_jwt`。node_daemon 每次启动把它登记进 system-config。带 `--owner-proof` 却没给需要的设备文档时返回 `device_doc_required`；命令行用 `--skip-owner-check` 时只给警告。Zone 文档里嵌的那份设备文档不改（运行时不从那里读 `support_container`）。

**导入转换。** 在 `readers.toml` 的 `convert` 字段登记，由数据的所有者实现（`backup/convert.rs`），按 reader 顺序在复制之后、migrate 之前运行：

| reader | 转换 |
| --- | --- |
| `system-config` | 换了目录或宿主系统时删除 `nodes/<node>/settings` 的 `executor.owner_agents`（node_daemon 只在缺少时按本机生成一次） |
| `host-account` | 本机不是 Linux 或没有同名账号就不恢复 `etc/host_account.json` |
| `named-store` | 外置 store 改成 `storage/` 下的相对路径 |
| `agent-storage` | 会话登记的 `location`、工作区的 `location.directory`、Goal 的 `initial_skills[].ref` 换成本机路径（另一种系统的路径写法也认）；换了地方时删掉会话的 `binding.json`，下次重新绑定；`<root>` 外不存在的会话标成不可达 |

**重置。** 节点已激活时先生成 `identity` 级备份（默认放在发起者主目录的 `buckyos_backup/`），写不成功就不往下做；然后写 `.node-updater/reset.json`，先删身份，再删数据区（含缓存和运行状态）、日志、本安装的应用容器和没有容器使用的实例卷；按 `.buckyos_installer_defaults/` 或本构建内置的安装默认文件补回。中途中断时节点以未激活状态启动，再跑一次 `reset` 做完。

**验收（verify）。** 读 `verify/checklist.json`，`--via local` 把 Zone 的主机名解析到 `127.0.0.1:443`，`--via public` 按系统解析；等服务就绪后并发请求每个可用的地址，核对状态码、大小、JSON 字段。本机一遍全部通过才算恢复成功。

**结果。** 新子命令沿用本节第 6 部分的结果文件，`status` 增加 `busy`、`not_stopped`、`source_changed`、`not_activated`、`unportable_names`、`not_empty`、`unsupported_topology`、`backup_invalid`、`owner_mismatch`、`environment_mismatch`、`no_space`、`io_failed`、`cancelled`、`verify_failed`、`device_doc_required`；各子命令的附加字段和进度行（标准输出每行一个 JSON）、取消（标准输入一行 `cancel`）见任务书 §3.4 与客户端的 `src-tauri/src/node_backup/`。

## 二、重试验收用例

| 故障位置 | 本次安装与重跑同一构建的预期结果 |
| --- | --- |
| A 已暂存，B 转换失败或在静默模式下需要用户确认 | 本次安装返回失败，删除暂存结果。A、B 正式数据及 schema 均与迁移前一致，程序文件完整。重跑需重新检查并准备。 |
| 最终 apply 在两个数据区之间中断 | 服务保持停止。重跑先核对提交进度，验证恢复后只有完整旧状态或完整目标状态可供服务使用。 |
| 最终 apply 已完成，进程在返回结果前中断 | 重跑根据持久记录和正式数据的目标 schema 确认提交完成，跳过重复写入。 |
| 所有模块已迁移成功，安装程序在覆盖部分程序文件后报错 | 第一次安装保持停服。第二次运行原构建时所有模块均跳过，`node_updater` 返回成功。安装程序重新覆盖程序文件。验证服务仅在部署完成后启动，运行的是目标版本。 |
