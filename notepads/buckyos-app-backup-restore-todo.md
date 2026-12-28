# BuckyOS APP「数据备份 / 导出 + 系统恢复」实施 TODO

日期：2026-11-30。状态：**11-30 至 12-01 已实施，未提交**（实施记录在 §10）。owner 当天答复了 Q1–Q9（原话在 §9.1）和 N1–N4（原话在 §9.2），同日又答复了 P1–P4（§9.3）。正文已按答复改写。替 owner 先选的做法在 §8；实施中新出现、要 owner 定的事在 §10.3。

涉及仓库：

- buckyos：`node_updater`（核心）、`buckyos-api` 的 `node_control`、nfs_server、homestation、aiworkspace、文档与手册。文件名规则（§3.14）另外涉及 `buckyos-api`、nfs_server、control_panel、msg_center、agent_tool、`tools/buckyos-agent`、Desktop。
- buckyos-websdk：文件名规则的 TS 版。
- BuckyOSApp：界面、选目录、账号校验、调起 `node_updater`。
- pve-pack-system、buckyos-pack-installer：不改安装流程。安装包里已经带着 `bin/node-updater/node_updater`（[bucky_project.yaml](../src/bucky_project.yaml) 的 `modules.node_updater`）。

源码核对基线：buckyos `0a72c743e`、BuckyOSApp `7c778e4`（main）、pve-pack-system `d0d8bc2`。§2 的内容都是读这几份代码得出的；标【本机】的是在开发机的 Zone（Linux，`/opt/buckyos`）上看到的；标“待核对”的由 T0 确认，结果写到本文末尾新增的实施记录里，与正文不一致时以记录为准。

用词：

- **节点**：装在这台电脑上的 BuckyOS Desktop（单机版，一个 OOD），根目录 `$BUCKYOS_ROOT`，下文写作 `<root>`。
- **客户端**：BuckyOS APP。
- **宿主系统**：节点所在电脑的操作系统（macOS、Windows、Linux）。
- **备份目录**：一次导出生成的那个文件夹。
- **导出 / 导入 / 重置**：本文的三个动作。导入就是恢复。
- **空节点**：装好了、没有激活、也没有任何用户数据的节点。

## 0. 结论先行

1. **当前的核心需求是换宿主系统（owner，Q4）：** macOS 上空间不够了，导出，到 Windows 上恢复后继续跑。第一个要跑通的验收场景就是它（§6 的 V2），实施顺序也按它排（§5）。
2. **导出、检测、导入、重置、验收都做成 `node_updater` 的子命令。** 客户端只做界面、选目录、账号校验和调起。CI 只出 Windows、macOS、Android 的客户端，Linux 用户直接用同一套命令行。
3. **导入 = 把备份放进空节点，再跑一次现有的 `migrate`。** “旧版本导出、新版本恢复”因此不需要另写转换：覆盖安装能迁移的格式，导入就能迁移（§3.7）。新写的是“换了地方”带来的转换：安装目录不同、宿主系统不同（§3.8）。
4. **备份目录 = 清单 + 索引 + 按 `<root>` 相对路径存放的数据 + 验收清单**（§3.2）。不加密，是一个普通文件夹，用户可以用自己的工具继续处理，比如增量上传到 NAS（owner，Q2）。数据属于谁，以备份里的 `etc/node_identity.json` 为准。
5. **第一版只有全量备份（owner，Q1）。** 格式里留了“备份级别”一项；重置前强制做的身份备份用的就是同一种格式的 `identity` 级（owner，Q5）。
6. **账号规则：只有 Zone 的 owner 能恢复（owner，Q3）。** 客户端当前身份的 DID 和公钥要与备份一致，并用 owner 密钥对这次恢复签名，`node_updater` 验签后才动手（§3.10）。
7. **“恢复成功”落成一份可执行的清单。** 分享链接、Public 文件、`/ndn/` 公开对象、HomeStation 和 AIWS 的发布页都算（owner，Q6）。导出时离线生成清单，恢复并启动后逐条访问（§3.11）。
8. **不加启动守卫（owner，Q9）。** 操作中途电脑重启，BuckyOS 照常自动启动，这次操作算失败，用户重新走“停服务 → 导出”。导出成功必须能恢复：导出结束前核对服务一直没起来、源数据没变过，否则不算成功（§3.5）。导入中途重启按同样的原则处理（§3.7，N1）。
9. **文件名的兼容性从源头管（owner，N4）。** 备份和导入都不改名、不转义。BuckyOS 自己建的文件、允许用户写进来的文件，名字在写入时就要三个宿主系统都放得下：定一条规则、一个函数，各个写入口都用它（§3.14，F 组任务）。现在各入口各有各的检查，nfs-server 的只拦 `/`、`\` 和空字符（§2.6）。BuckyOS 管不到的写入（Agent 跑的程序、应用自己写的数据）和存量数据，在导出时用同一条规则查出来，用户在系统里改掉再导。
10. **恢复保证的是数据都在，不保证每个应用都能运行（owner，N3）。** 这是两回事：正常工作的 BuckyOS 也可能有应用起不来，但它的数据在。full 的备份可以恢复到 lite 的节点上，检测时把在本机运行不了的应用列出来，只是告知。
11. **读代码发现、要顺带解决的：**
   - Windows 上停服会删除计划任务和启动项，再启动时不恢复，开机自启就丢了（K2）。
   - 客户端没有选本机目录的能力，也没有调用过 `node_updater`（A1、A2）。
   - 在线安装器的卸载保留身份，现在没有现成的办法回到未激活，重置要新写（U9）。
   - Agent 会话登记里存的是绝对路径【本机】，换目录、换系统都要改写（U8）。
   - system-config 里有 `"os":"linux"`、`"arch":"x86_64"` 这样的值【本机】，换宿主系统后是否会自己更正要先查清（T0-10）。

## 1. 目标与范围

owner 的要求（2026-11-30，G8–G13 来自当天对 Q1–Q9、N1–N4 的答复）：

| 编号 | 要求 |
| --- | --- |
| G1 | 客户端提供“数据备份 / 导出”和“系统恢复”。 |
| G2 | 导出前提示要先停止当前的 BuckyOS；弹窗让用户选一个目录。 |
| G3 | 恢复 = 基于这个目录，把系统恢复到导出时的状态。推荐在刚装好、未激活、没有任何数据时做。 |
| G4 | 备份目录里有 meta 文件，记录数据属于哪个用户。与客户端当前账号无关的备份不能导入：要用当时的账号来恢复。 |
| G5 | 恢复成功的判断标准：这个 Zone 之前分享的 URL 都可用。 |
| G6 | 机器已经激活时，引导用户先备份当前系统，再把机器重置成刚安装未激活的状态，然后导入。 |
| G7 | 核心代码在 node_updater。旧版本导出的数据可以用新版本恢复，相同版本效果最好。导入时先检测，判断旧数据要不要转换。本质上是一种更安全的覆盖安装。 |
| G8 | 支持不同宿主系统之间互相恢复。BuckyOS 的设计基本上与宿主无关；macOS 导出、Windows 恢复是现在的核心需求。 |
| G9 | 备份不加密。用户自己用别的工具继续处理这个文件夹。 |
| G10 | 可以有多个备份级别，第一版支持全量就够。 |
| G11 | 导出成功必须能恢复。中途重启就从头导出，不为此拦着 BuckyOS 启动。 |
| G12 | 恢复保证数据都在。应用不能启动没关系，有时只是想看到数据；存在和能运行是两个概念。 |
| G13 | 文件名的兼容性从源头解决：BuckyOS 创建的文件、允许用户写入的文件，都要认真控制文件名的兼容性。 |

范围：

- 只针对 BuckyOS Desktop 单机版（一个 OOD、system-config 用本机 sled、RDB 用本机 SQLite），与 node_updater 的适用范围相同。多 OOD 的 Zone、非 OOD 节点上直接拒绝。
- 客户端入口只在桌面端。手机上没有本机节点，不出现入口。
- 客户端自己的数据（钱包 `wallet.store`、Zone 列表、钥匙串里的口令）不在这份备份里。身份靠已有的“备份身份（助记词）”。恢复前用户要先在客户端里有这个身份。
- 不做定时备份、备份到 Zone 或云端。同一个目录重复导出时就地更新（让增量同步工具只传变化的部分）也不在第一版，格式不妨碍以后做。
- 与 [故障诊断和恢复规划（beta3）](../doc/BuckyOS%20系统故障的诊断和恢复%28beta3%29.md) 的关系：本文是其中“全系统重建后恢复”在单机版上的最小实现；多设备拓扑恢复不在本文。

## 2. 现状

### 2.1 核心数据在哪里

来源：[make_config.ts](../src/make_config.ts)（开发环境的无界面激活，写出的文件与真实激活一致）、[active_server.rs](../src/kernel/node_daemon/src/active_server.rs) 的 `write_activation`、[readers.toml](../src/kernel/node_updater/readers.toml)（32 个 reader，是持久化数据的登记表）、[path_usage.md](../doc/path_usage.md)、[key data.md](../doc/key%20data.md)。

| 位置 | 内容 | 备注 |
| --- | --- | --- |
| `etc/node_identity.json` | `buckyos.node_identity.v2`：`zone_did`、`owner_did`、`owner_public_key`、`device_name`、`device_did`、`zone_iat` | **有它就是已激活**（[node_daemon.rs:1969](../src/kernel/node_daemon/src/node_daemon.rs#L1969)）。备份的归属以它为准 |
| `local/identity/<设备主机名>/`、`security/<设备主机名>/authentication.private.pem` | 设备 DID 文档、两份 JWT；设备私钥 | 没有设备私钥，SN 和别的 Zone 不认这台设备 |
| `security/start_config.json` | `buckyos.start_config.v1`：owner 文档、Zone 名、各 JWT、管理员密码摘要、`enabled_features`、`domain_hosting` | 首次启动时 scheduler `--boot` 用它生成 `boot/config` |
| `etc/zone_document.jwt`、`etc/<zone>.zone.json`、`etc/<zone>.zone_lkgs.json`、`etc/sn_zone_info.json`、`etc/node_gateway_params.json`、`etc/.buckycli/` | 激活产物和 Zone 文档的本地副本 | |
| `local/identity/<域名>/`、`_.<域名>/` 与 `security/` 下的同名目录，`security/dns_credentials/` | Zone 域名的证书、私钥，DNS 服务商 token | 用户上传的证书（`renewal.manager = manual`）丢了系统补不回来 |
| `etc/host_account.json` | Agent 在宿主机上用的 OS 账号（只有 Linux 有） | 换一台机器不一定有这个账号 |
| `etc/machine.json`、`etc/product.json`、`etc/desktop_runtime.json`、`etc/.last-buckyos-install.json` | 所在网络（`web3_bridge`、`bns_host`）、版本类型（full / lite）、macOS 绑定的 OS 用户、安装完成记录 | **属于这次安装和这台电脑，不属于 Zone** |
| `local/system_config/` | sled。Zone 的 KV 真相源：`boot/config`、用户、设备、服务与应用的 spec、RBAC、verify-hub 私钥、各服务设置 | reader 从它的快照定位各个 SQLite（[readers/sql.rs](../src/kernel/node_updater/src/readers/sql.rs) 的 `discover`） |
| `data/<服务>/`、`data/<用户>/<应用>/` | RDB `user_data` 分区的 SQLite：msg-center、task-manager、repo-service、aicc、homestation、nfs-server 的桶索引 | |
| `data/.fsdb/` | nfs-server 的 `filedb.sqlite`（ACL、分享、授权）、`copy.sqlite` | 分享链接的密钥 `share_token_secret` 在 filedb 里 |
| `data/aiworkspace/`、`data/srv/`、`data/home/<用户>/` | 工作区库；`srv/publish`（Public）、`srv/library`；用户文件和各 Agent 的 AgentRoot | |
| `data/var/` | verify-hub 登录会话库、网关运行状态 | 卸载时会删 |
| `storage/` | named store（对象和 chunk），由 `named_store.json` 定位；Agent 的私有 storage | `named_store.json` 里的路径可以指到 `<root>` 之外（`configured_external_db`） |
| `local/` 的其余部分 | kmsg 队列、`node_daemon/executor` 执行记录、task-manager 的 local 分区、`did_docs` 缓存 | 文档里的定位是“本机运行状态” |
| `bin/`（除 `applist.json`）、`libexec/`、`tools/`、`logs/`、`data/cache/` | 程序文件、扩展工具、日志、可重建的缓存 | 【本机】`bin` 2.4 G、`tools` 2.4 G、`logs` 855 M；`data` + `storage` + `local` 合计约 300 M |

### 2.2 node_updater 现在能做什么

- 子命令只有 `preflight`、`migrate`、`record-install`，另有 `--version`、`--identity`（[main.rs:26](../src/kernel/node_updater/src/main.rs#L26)）。没有导出、导入。
- `migrate`：停服后在 `<root>/.node-updater/` 取独占锁，各 reader 把数据拷到私有工作目录里校验或转换，全部通过才统一提交，带日志和回滚（[transaction.rs](../src/kernel/node_updater/src/transaction.rs)）。结果写成 JSON：`status`（`success` / `unsupported_schema` / `migration_failed`）、`phase`、`recovery`（`unchanged` / `rolled_back` / `incomplete` / `committed`）、`module`、`area`、`reason`、`source_build`。
- reader 只读正式数据，SQLite 从不在正式路径上打开（连同 WAL 一起拷走再开）。路径里出现符号链接一律拒绝。
- 目前没有需要兼容的历史格式：数据与当前格式不一致就返回 `unsupported_schema`。设计见 [Node Updater 设计](../product/buckyos_desktop_installer/Node%20Updater%20设计.md)。
- 停服不归它管，由安装器做（Linux 见 pve-pack-system `installer/linux.sh` 的 `stop_writers`：systemd 守卫文件 + `bin/stop.py` + 查 `/proc` + 查容器）。

### 2.3 客户端现在有什么、缺什么

| 事项 | 现状 |
| --- | --- |
| 账号 | 本地钱包。当前身份的 owner DID 是 `did:bns:<名字>`（`StoredDid::account()`），公钥是 owner 文档里的 Ed25519 JWK。[did/commands.rs](../../BuckyOSApp/src-tauri/src/did/commands.rs) 的 `sign_json_with_active_did(password, payloads, key_id)` 用 owner 密钥签出 EdDSA JWT，解绑 Zone 已经在用（`src/features/did/unbindZone.ts`） |
| 控制本机节点 | [node_control.rs](../../BuckyOSApp/src-tauri/src/node_control.rs) 是 buckyos `src/kernel/buckyos-api/src/node_control.rs` 的拷贝，文件头要求与上游保持一致。有 `node_check`、`node_start`、`node_stop`；`resolve_buckyos_root()` 的顺序是环境变量 → macOS LaunchAgent 里的值 → Windows `%APPDATA%\buckyos`、`%USERPROFILE%\buckyos`、`C:\buckyos` → 其它平台 `/opt/buckyos` |
| 是否激活 | `node_check` 只看 `etc/node_identity.json` 在不在，不读内容。客户端不知道本机节点属于哪个 Zone、哪个 owner |
| 托盘 | [tray.rs](../../BuckyOSApp/src-tauri/src/tray.rs) 的 `tray_start_service` / `tray_stop_service` / `tray_restart_service`，状态枚举 `ServiceStatus` |
| 设置页 | [Setting.tsx](../../BuckyOSApp/src/pages/main/Setting.tsx)。“这台电脑”一组（`StartupSection`，仅桌面）。**`/setting/backup` 已经被“备份身份（助记词）”占用**，文案键是 `settings.backup_*` |
| 激活入口 | [FirstZone.tsx](../../BuckyOSApp/src/features/home/FirstZone.tsx)：桌面端探测到本机节点未激活时显示“激活”。激活页是节点自己的页面，客户端只提供钱包接口 |
| 缺：选本机目录 | 没有 `tauri-plugin-dialog`，也没有别的原生文件选择（owner 已同意加，Q7） |
| 缺：提权 | 没有任何 sudo / pkexec / UAC 代码。命令都以客户端的用户身份运行 |
| 缺：外部程序 | 除了 `node_daemon` 和系统自带命令，没有调过 `<root>/bin` 下的东西；没有出现过 `node_updater` |
| 缺：重置 | 没有重置、卸载本机节点的功能。`node_control.rs` 设计注释 §8 只列了 `node.factory_reset_prepare` 等名字，没有实现 |
| 国际化 | 9 种语言，`src/i18n/translations.test.ts` 要求每个键在所有语言里都有（`tray.*` 除外） |
| 加命令 | 要改四处：`src-tauri/build.rs` 的 `COMMANDS`、`capabilities/*.json`、`lib.rs` 桌面端的 `generate_handler!`、需要时手机端的列表 |

### 2.4 已有的相关东西

- [etc/backup.py](../src/rootfs/etc/backup.py)：一个独立脚本，只备份和还原身份文件（`node_identity.json`、`machine.json`、`start_config.json`、设备身份目录、Zone 证书、DNS 凭据），默认放到 `~/buckyos_backup/<zone 名>/`。本文不动它；重置前的身份备份覆盖同样的文件，换用新格式。
- 卸载：在线安装器的 `uninstall.sh` 默认保留数据、配置和身份，加 `--delete-data` 也保留身份；开发用的 [uninstall.py](../src/uninstall.py) 默认保留 `data/home/`、`data/srv/`、`storage/`。**所以“卸载后重装”得到的不是空节点**：节点仍然是已激活的，上一个 Zone 的数据也多半还在。现在没有现成的办法让节点回到未激活，重置要新写。
- 安装器把 `data_paths` 的默认内容放在 `<root>/.buckyos_installer_defaults/`，目标不存在时才复制过去（pve-pack-system `installer/linux.sh`）。重置可以用它重新播种。开发安装（`start.py`）没有这个目录。
- [make_config.ts](../src/make_config.ts) 的 `makeUnactivatedIdentityConfig`：未激活时 `etc/node_gateway_params.json` 的内容（`device_did = did:bns:unactivated.local`、`rtcp_port = 2980`）。

### 2.5 影响设计的事实

1. **Agent 会话登记存绝对路径**【本机】：`data/home/<用户>/agents/<agent>/state/sessions/<id>.json` 的 `location` 是 `/opt/buckyos/data/home/…/sessions/<id>`。reader 会照这个路径去找会话目录，找不到且没有“不可达”标记就报 `unsupported_schema`（[readers/files.rs](../src/kernel/node_updater/src/readers/files.rs) 的 `agents`）；在 Windows 上它还要求路径以盘符开头。节点 runtime（host）的会话目录可以在 `<root>` 之外。
2. **system-config 里没见到安装目录，但有宿主信息**【本机】：对 sled 库做字符串搜索，没有 `/opt/buckyos`；有约 100 处 `"os":"linux"`、`"arch":"x86_64"`。是哪些键、换宿主后会不会被运行时重新上报，没查（T0-10）。`storage/named_store.json` 默认用相对路径。
3. **数据树里有符号链接**【本机】：Agent 工作区的 `node_modules/.bin/*`。`transaction.rs` 和 reader 遇到链接就拒绝，导出不能照搬这条规则。Windows 上建符号链接要权限。
4. **SQLite 带 WAL**【本机】：`filedb.sqlite-wal` 4 M、`sessions.db-wal` 4 M。只拷主文件会丢数据。
5. **对外地址依赖的数据：**
   - 分享链接（[share/mod.rs](../src/frame/nfs_server/src/share/mod.rs)）：`https://share.<zone>/s/<token>`，`token = HMAC(share_token_secret, cap_id)`；密钥和分享表在 `data/.fsdb/filedb.sqlite`；内容是 named store 里的快照对象，由桶 `zone/nfs-server/_/shares` 保留（桶索引在 `data/nfs-server/`，对象在 `storage/`）。
   - Public：`https://public.<zone>/<路径>`，对应 `data/srv/publish/`。
   - `/ndn/`（[ndn/mod.rs](../src/frame/nfs_server/src/ndn/mod.rs)）：`https://<zone>/ndn/<objid>`，对象的根绑定在 nfs-server 的两个公开桶（`nfs_public_objects_bucket`、`nfs_public_cache_bucket`）里才匿名可读。
   - HomeStation（[http.rs](../src/frame/homestation/src/http.rs)）：`https://<zone>/home/<用户>`、`/home/<用户>/feed`、`/home/<用户>/objects/<id>` 等。
   - AIWS：`ws.publish { entity_id, name? }` 发布一个实体，名字是链接的最后一段，改名后旧名仍然有效（[source.rs](../src/frame/aiworkspace/store/src/source.rs) 的 `publish_entity`）。完整的地址形式待核对（T0-12）。
   - 要这些地址继续可用，还需要同一个 Zone 身份、设备私钥、证书和 system-config。
6. **Windows 停服会删自启**：`node_stop` 在 Windows 上删除计划任务 `BuckyOSNodeDaemonKeepAlive` 和启动项 `BuckyOSDaemon`；`node_start` 只执行 `schtasks /Run`，任务不在时退回直接起进程，不重建（`node_control.rs` 的 `stop_host_service`、`start_via_scheduled_task`）。导出要“停 → 导 → 再启动”，会把开机自启弄丢。
7. **没有东西拦着 node_daemon 启动**：`.node-updater/` 的锁和事务日志只有 node_updater 自己看。owner 定了不加（Q9），所以设计要保证：BuckyOS 在操作中途起来时，这次操作明确地算失败，而且能从头再来。
8. **各平台 `<root>` 的属主不同**：Linux 的 deb 安装是 root 属主、node_daemon 以 root 运行；macOS 是绑定的那个 OS 用户；Windows 默认在 `%APPDATA%\buckyos`。待核对（T0-1）：macOS、Windows 上客户端的用户能否直接读写全部数据区。
9. **每个平台都有 full 和 lite 两种版本类型**（`src/product/full.json`、`lite.json`，安装包名 `buckyos` / `buckyos-lite`）。lite：`container = false`、`user_service_apps = false`、`max_running_agents = 1`。换宿主时版本类型可能跟着变。

### 2.6 文件名：现在各个入口怎么检查

没有统一的规则，每个入口各写了一份：

| 入口 | 位置 | 现在的检查 |
| --- | --- | --- |
| Files、上传、复制移动、解压、Public | nfs-server 的 [fsutil.rs](../src/frame/nfs_server/src/fsutil.rs) `validate_name`（25 处调用） | 只拒绝空名、`.`、`..`、`/`、`\`、空字符、超过 255 字节和两个内部前缀。`< > : " ? *`、竖线、控制字符、结尾的点和空格、Windows 的设备名、只差大小写的同名，都放行 |
| 同上，界面一侧 | Desktop 的 `filebrowser/data/schemas.ts` `entryNameSchema` | 与 nfs-server 相同 |
| 上传文件夹 | websdk 的 `ndm_client.ts` `validateName` | 拒绝 `/`、`\`、控制字符和盘符开头，其余放行 |
| 下载 | control_panel 的 `download_mgr.rs` `sanitize_filename` | 把 Windows 不允许的字符和控制字符换成 `_`，截到长度上限；不管结尾的点和空格、设备名 |
| Telegram 附件 | msg_center 的 `tg_tunnel.rs` `sanitize_file_name` | 只留 ASCII 字母、数字和 `. _ -`，其余字符直接丢掉。中文、日文的文件名会被丢光，退回 `attachment.bin` |
| Agent 的文件工具 | agent_tool 的 `file_tools.rs`、`path_utils.rs` | 不检查名字 |
| Agent 的 TS 工具 | `tools/buckyos-agent` | 各命令自己拼文件名，例如 `site` 用网址拼 fixtures 的名字 |
| BuckyOS 管不到的 | Agent 用命令跑的程序（`npm install`、`git clone`、解压）、应用自己写的数据、SMB 客户端（Samba 直接写盘，不经过 nfs-server） | — |

`validate_name` 同时用在两种地方：检查新名字，和按名字找已有的文件。列目录时名字通不过就不显示（[namespace.rs](../src/frame/nfs_server/src/namespace.rs)），重命名时源名字也要通过（[mutate.rs](../src/frame/nfs_server/src/mutate.rs)）。直接把它收紧，已有的不合规文件会从列表里消失，也没法改名。

【本机】用 §3.14 的 R1–R5、R7 扫了开发机 Zone 的 `data/`、`storage/`、`local/`、`etc/`（6254 个条目，另有 10 个目录没有权限读）：

- 没有含 Windows 不允许字符的名字，没有结尾是点或空格的，没有设备名，没有同目录下只差大小写的。最长的名字 85 字节。
- 最长的相对路径 223 个字符，是 Agent 的 Goal 作业目录下用网址拼出来的 fixtures 文件名。超过 160 个字符的有 820 条，都在 Agent 目录下（会话的运行目录和状态）。Windows 默认的 `<root>` 是 `C:\Users\<用户>\AppData\Roaming\buckyos`，约 40 个字符，加上 223 就过了 Windows 默认的 260 上限。
- 这个 Zone 是当天重新部署的，用户文件很少，不代表用了很久的 Zone。NFC（R6）没扫。macOS、Windows 上的 Zone 没扫（T0-14）。

## 3. 设计

### 3.1 分工

```
客户端（界面）
  选目录、展示检测结果、账号比对、让用户输口令并用 owner 密钥签名
  调起 <root>/bin/node-updater/node_updater，读进度，展示结果
        │
node_updater（核心）
  status   有没有没做完的操作；节点属于谁；是不是空节点
  export   停服（可选）→ 校验 → 复制 → 生成索引、清单、验收清单 → 核对没被改过 → 启动（可选）
  inspect  读备份：属于谁、哪个版本和系统导出的、本机能不能恢复、要做哪些转换
  import   校验空节点和归属 → 复制 → 导入转换 → migrate → 落定 → 启动（可选）
  reset    先备份身份文件，再把节点清回刚安装未激活的状态
  verify   恢复后逐条访问验收清单
        │
node_control（buckyos-api，已有）          停服、启动、查残留进程
nfs_server / homestation / aiworkspace 的库函数   离线列出各自对外发布的地址（K3）
```

`node_updater` 已经链接了 `buckyos-api`，可以直接调 `node_control::node_stop` / `node_start`。这样一次操作只有一个进程，命令行用户和客户端走同一条路。node_daemon 不改。

### 3.2 备份目录的格式

用户选一个目录，导出在里面新建 `BuckyOS-Backup-<zone 主机名>-<YYYYMMDD-HHMMSS>/`：

```
backup.json            清单，最后写入；它存在且 state = complete 才算一份完整的备份
index/files.jsonl      索引：每个文件、目录、链接一行
payload/               数据，按 <root> 的相对路径存放
  etc/ …               外置的安全目录也统一放在 payload/security/
  security/ …
  local/ …
  data/ …
  storage/ …
verify/checklist.json  验收清单（§3.11）
export.log
```

`backup.json`（`schema = buckyos.backup.v1`）：

```json
{
  "schema": "buckyos.backup.v1",
  "backup_id": "<uuid>",
  "level": "full",
  "state": "complete",
  "created_at": 0, "finished_at": 0,
  "owner":  { "did": "did:bns:alice", "public_key": { "kty": "OKP", "crv": "Ed25519", "x": "…" } },
  "zone":   { "did": "did:web:…", "hostname": "…" },
  "device": { "name": "ood1", "did": "…" },
  "exported_by": "did:bns:alice",
  "source": {
    "build": "0.7.0+build261130",
    "updater_build": "…",
    "schemas": { "…": "node_updater --identity 里的 reader schema 表" },
    "platform": "arm64-macos",
    "edition": "full",
    "root": "/opt/buckyos",
    "network": { "web3_bridge": "…", "bns_host": "…" }
  },
  "validated": true,
  "content": { "files": 0, "bytes": 0, "index_sha256": "…", "areas": [ { "path": "data/", "files": 0, "bytes": 0 } ] },
  "warnings": [ "…" ],
  "checklist": { "share": 0, "public": 0, "ndn": 0, "homestation": 0, "aiws": 0 }
}
```

规则：

- `level`：`full`（全量，第一版 `export` 只做这一种）或 `identity`（只有身份文件，重置前自动生成，§3.9）。以后加别的级别用同一个字段。
- `owner`、`zone`、`device` 只是 `payload/etc/node_identity.json` 的摘要。导入时两边不一致就判备份无效，**归属以 payload 为准**。
- `source.build` 取自 system-config 的 `system/buckyos_info`（`version` + `build_version`，与 `prepare()` 现在算 `source_build` 的办法相同）。
- 索引一行一个条目：相对路径（统一用 `/`）、类型（文件 / 目录 / 链接）、大小、sha256、mode、属主名、mtime；链接记目标，**不在 payload 里建真的链接**。mode 和属主只在来源是 Unix 时才有。
- payload 里的路径就是原来的相对路径，**不改名、不转义**（owner，N4：文件名从源头管，§3.14）。通过校验的备份里，每个名字在三个宿主系统和常见的移动硬盘格式（exFAT、NTFS）上都放得下。写 payload 时只新建、不覆盖：目标文件系统把两个名字当成同一个时，导出失败并指出是哪两个，不会悄悄少一个文件。**恢复只认索引**，不靠列目录来得到名字。
- **备份目录会被别的工具搬来搬去（Q2）。** 所以：恢复不依赖备份目录里文件的权限、属主和时间；导入时逐个文件核对摘要；payload 里的文件保留原来的 mtime，方便同步工具判断有没有变；payload 里没有链接、没有特殊文件。
- 备份目录本身的权限：目录 0700、文件 0600，属主是发起导出的用户（以 root 运行时改回给调用者），否则用户自己删不掉。

### 3.3 导出范围

原则：**与覆盖安装保留的范围一致**，即 `bucky_project.yaml` 的 `data_paths`，去掉日志和缓存。程序文件的清单在构建时从 `bucky_project.yaml` 的 `apps.buckyos.modules` 取，导出和导入都不碰这些路径。

| 路径 | 导出 | 导入时 |
| --- | --- | --- |
| `security/`（含外置安全目录） | 全部 | 写入本机的安全目录 |
| `local/system_config/`、`local/identity/` | 全部 | 写入 |
| `local/` 其余 | 全部，除 `did_docs/`（缓存） | 写入；哪些不适合换机器、换系统，T0-3 逐项定 |
| `data/` | 全部，除 `data/cache/` 和各 AgentRoot 的 `.cache/` | 写入 |
| `storage/` | 全部；`named_store.json` 指到 `<root>` 外的 store 也带上 | 写入；外置的 store 放回 `storage/` 下并改写 `named_store.json`（U8） |
| `etc/` 里不属于程序文件的 | 全部，除下一行 | 写入 |
| `etc/machine.json`、`product.json`、`desktop_runtime.json`、`.last-buckyos-install.json`、`devenv.json`、`cross_zone_socks*.json` | 不导出；`machine.json` 的网络和 `product.json` 的 edition 记进清单 | 保留本机的 |
| `etc/host_account.json` | 导出 | 本机是 Linux 且有这个账号才写入，否则丢弃并给出提示 |
| `bin/applist.json` | 导出 | 写入 |
| `bin/` 其余、`libexec/`、`licenses/`、`share/`、`tools/`、`logs/`、`tmp/`、`.node-updater/`、`.buckyos_installer_defaults/` | 不导出 | — |
| Docker 的应用实例卷、镜像 | 不导出 | 由 node_daemon 按 system-config 重新部署；实例卷里的依赖缓存、Agent 浏览器的登录状态会丢 |
| `<root>` 之外的会话目录、链接指向的宿主目录 | 不导出，列进 `warnings` | 会话标成不可达（U8） |

AgentRoot 的 `.cache/` 是原生 runtime 下 Agent 的依赖缓存和浏览器目录（[path_usage.md](../doc/path_usage.md)），与容器形态下不导出实例卷是同一回事。套接字、管道、设备文件跳过并记一条警告。

### 3.4 命令与结果

```
node_updater status  --root <root> --result <json>
node_updater export  --root <root> --security-root <dir> --profile full|lite --dest <目录> [--level full]
                     [--dry-run] [--stop] [--leave-stopped] [--exported-by <did>] [--no-validate] --result <json>
node_updater inspect --backup <备份目录> [--root <root> --security-root <dir> --profile …] [--deep] --result <json>
node_updater import  --root <root> --security-root <dir> --profile … --backup <备份目录>
                     --owner-proof <文件> | --skip-owner-check   [--stop] [--start-after] --mode interactive|silent --result <json>
node_updater reset   --root <root> --security-root <dir> --profile … [--identity-backup <目录>]
                     [--stop] [--start-after] --mode interactive|silent [--yes] --result <json>
node_updater verify  --backup <备份目录> --via local|public --result <json>
```

- 现有的 `preflight`、`migrate`、`record-install` 和它们的结果格式不变（安装器在用，[tests/installer_contract.rs](../src/kernel/node_updater/tests/installer_contract.rs)）。
- 结果沿用现有 `Report` 的字段，`status` 增加：`busy`（另一个 node_updater 占着锁）、`not_stopped`、`source_changed`（导出期间服务起来过或数据被改过）、`not_activated`（没有可导出的东西）、`unportable_names`（有名字不符合 §3.14 的规则：导出时指不是三个宿主系统都放得下，检测和导入时指本机放不下；结果里列出路径和违反的规则）、`not_empty`、`unsupported_topology`（不是单 OOD）、`backup_invalid`、`owner_mismatch`、`environment_mismatch`（不是同一个网络）、`no_space`、`io_failed`、`cancelled`。`recovery` 的四个值含义不变。
- 进度：标准输出每行一个 JSON，`{"phase": "copy", "area": "storage/", "files_done": 0, "files_total": 0, "bytes_done": 0, "bytes_total": 0}`。写标准输出失败（客户端退出了）不影响操作本身。
- 取消：从标准输入读到一行 `cancel` 时取消；输入被关闭不算取消。导出随时可以取消。导入只在“复制”阶段可以取消，之后的阶段不响应。
- 不带 `--stop` 时只检查服务已停，没停就返回 `not_stopped`；带上则自己调 `node_control::node_stop`（含容器），再确认没有残留进程。
- 结束后的启动：`export` 带了 `--stop` 时，不论成败，原来在运行就重新启动，除非带 `--leave-stopped`（Q8）。`import`、`reset` 的 `--start-after` 只在成功时启动。
- `reset` 的确认：`interactive` 时用现有的提问方式问一次（[preflight.rs](../src/kernel/node_updater/src/preflight.rs) 的 `ask`）；`silent` 时必须带 `--yes`。
- 所有会改数据或要求数据静止的命令都在 `<root>/.node-updater/` 取现有的那把独占锁。它只防两个 node_updater 同时跑，不拦 node_daemon。

### 3.5 导出

1. 取锁。检查：节点已激活；是单 OOD；`--dest` 不在 `<root>` 和安全目录里面。
2. 停服或确认已停。
3. 校验数据格式：跑一遍现有的 `readers::prepare`（只读），结果丢弃。通不过就中止并给出模块和原因。这一步同时把 `source.schemas` 和 `source.build` 定下来。
4. 遍历范围内的文件：
   - 校验名字：每个名字过一遍 §3.14 的规则。有不合规的就返回 `unportable_names`，列出路径和违反的是哪一条，不导出。用户回到系统里把它们改掉再导。
   - 估算：算总量；检查目标盘剩余空间（留余量）、文件系统的单文件上限（有超过 4 G 的文件而目标是 FAT32 就拒绝）。
5. 复制：边读边算 sha256，写进 `payload/` 和索引，记下每个源文件此刻的大小和 mtime。SQLite 的 `-wal`、`-journal` 一起带上，`-shm` 不带。不在正式路径上打开任何库。
6. 离线生成验收清单（§3.11）。
7. 回读校验：把写出去的文件重读一遍核对摘要。
8. **核对没被改过：** 服务仍然是停的；重新看一遍每个源文件的大小和 mtime，与第 5 步记下的一致。任何一项不符就返回 `source_changed`，不写 `backup.json`。
9. 落盘（fsync），最后原子写入 `backup.json`。
10. 对刚写好的备份跑一次 `inspect`，确认自己读得回来。
11. 放锁，按第 2 步之前的状态恢复服务（带 `--leave-stopped` 时不启动）。

源数据全程只读。**中途重启、断电、被取消、有人把服务启动了：都没有 `backup.json`，这个目录不算备份。** BuckyOS 该怎么自动启动还怎么启动，用户重新走“停服务 → 导出”，从头开始（owner，Q9）。有 `backup.json` 且 `validated: true` 的备份一定通过了第 3、4、7、8、10 步。

`--no-validate` 跳过第 3 步和第 4 步的名字校验，清单里记 `validated: false`。这样的备份只保证能恢复到读得懂这些格式、放得下这些名字的节点上。

`--dry-run` 只做第 1 步和第 4 步，不要求停服，也不停服。客户端在让用户停服之前用它显示大小、空间和不合规的名字。结果只供参考，正式导出在停服之后全部重做。

### 3.6 检测（inspect）

客户端在用户选了目录之后马上调用，不要求节点停服，不取锁，不写备份目录。

1. `backup.json` 存在、`schema` 认识、`state = complete`；索引的摘要与清单一致；清单里的归属与 `payload/etc/node_identity.json` 一致；`zone_document.jwt` 能用 owner 公钥验过。
2. 版本：比较 `source.schemas` 与本机 node_updater 的 schema 表，得出每个模块是“相同”“要转换”“不支持（太新 / 太旧）”。
3. 干跑：以 `payload/` 为根跑一遍 `readers::prepare`，工作目录放在系统临时目录，结果丢弃。数据里存的绝对路径按“源 `root` → `payload/`”换算（U6）。这一步给出与真正导入相同的结论。
4. 环境（带了 `--root` 时）：
   - 必须相同：`machine.json` 的 `web3_bridge.bns`、`bns_host`（不是同一个网络就拒绝）。
   - 可以不同：宿主系统、CPU 架构、安装目录、版本类型。不同时列出导入要做的转换（§3.8）和建不了的链接。
   - 名字：把索引里的名字按 §3.14 的规则过一遍，有本机放不下的就返回 `unportable_names` 并列出来，本机不改动。`validated: true` 的备份不会走到这里。
   - 只是告知、不影响能不能恢复的：在本机的版本类型上运行不了的应用、超出数量的 Agent（owner，N3：数据都在，能不能运行是另一回事）。
   - 本机是不是空节点；剩余空间够不够。
5. `--deep`：重算 payload 里每个文件的摘要。备份目录经别的工具搬运过之后，客户端在导入前建议做一次。

结果里给出：级别、归属、Zone、导出时间、源版本和源系统、本机版本和系统、总量、要转换的模块、不支持的原因、警告、本机当前状态（空 / 已激活 / 有残留数据）。第一版 `import` 只接受 `level = full`。

### 3.7 导入

前提：服务已停；本机是空节点。空节点的判定：没有 `etc/node_identity.json`，没有 `local/system_config/`，没有 `security/start_config.json`，`data/home/` 下没有用户目录，named store 里没有对象（上一次没做完的导入先由第 1 步清掉再判定）。不满足就返回 `not_empty` 并列出发现了什么，由调用方引导去重置。

1. 取锁；`.node-updater/` 里有上一次没做完的导入，先把它写过的东西清掉，回到空节点。
2. 做 §3.6 的第 1、2、4 步，验 `--owner-proof`（§3.10）。任何一项不过，本机不改动。
3. 写导入记录 `<root>/.node-updater/restore.json`（阶段 `copying`），落盘。
4. 按重置的清单清一遍数据区（空节点跑过未激活状态后会留下网关状态、日志之类），再照索引复制，边写边核对摘要。**顺序：先 `data/`、`storage/`，再 `local/`、`etc/`、`security/`；`etc/node_identity.json` 留到第 7 步。** 程序文件和 §3.3 里“保留本机的”那些路径不覆盖。
5. 导入转换（阶段 `converting`，§3.8）。
6. migrate：调用现有的 `prepare` + `Store::apply`。数据格式与本机版本不同的在这里转换；失败时它自己回滚到复制完成后的状态。
7. 落定（阶段 `finalizing`）：写 `etc/node_identity.json`，写 `etc/.last-buckyos-restore.json`（`buckyos.completed_restore.v1`：`backup_id`、源版本和系统、目标版本和系统、时间、警告），删除导入记录。
8. 放锁；带了 `--start-after` 就启动。启动后节点是已激活状态，`boot/config` 已经在 system-config 里，走正常的热启动。`system/buckyos_info` 由 system-config 按本机的安装完成记录刷新。

失败和中断：

| 发生在 | 处理 | 结果 |
| --- | --- | --- |
| 第 2 步之前或之中 | 不改动 | `recovery = unchanged` |
| 复制、转换、migrate 中失败或被取消 | 把本次写入的东西全部删掉，回到空节点，删除导入记录 | `recovery = rolled_back` |
| 任何阶段重启、断电、进程被杀 | 不拦 BuckyOS：`node_identity.json` 还没写，它以未激活状态启动。导入记录还在，`status` 报告有未完成的导入，客户端据此提示用户重新恢复；再次 `import` 先清回空节点，从头开始 | `status` 里 `pending = restore` |
| 落定之后启动失败 | 数据已经完整，属于启动问题，不回滚 | `success`，由调用方报告启动失败 |

导入只有两种结局：完整恢复，或者回到空节点重来。没有断点续传。未完成的导入留在盘上的那段时间里，节点是“未激活但有半份数据”：客户端的激活入口会拦住，别的设备上打开的激活页拦不住（§7，N1）。

### 3.8 导入转换

“版本不同”由 migrate 处理，这里处理“地方不同”：安装目录、宿主系统、版本类型。做成 reader 旁边的可选钩子，在 `readers.toml` 登记，由数据的所有者实现。检测（§3.6）先把要做的转换列给用户看。

| 转换 | 所有者 | 内容 |
| --- | --- | --- |
| 会话登记的 `location` | OpenDAN（agent-storage） | 源 `root` 开头的换成本机 `root`，分隔符和盘符按本机的写法；指到 `<root>` 之外、本机上不存在的，写“不可达”标记 |
| `named_store.json` 的外置路径 | cyfs-ndn（named-store） | 外置的 store 落到 `storage/` 下，路径改成相对的 |
| `etc/host_account.json` | node-daemon（host-account） | 本机不是 Linux，或没有这个账号，就不恢复 |
| 符号链接 | node_updater | 能建就建；建不了（Windows 没有权限）就跳过并记警告 |
| 属主和权限 | node_updater | U5：Unix 到 Windows 不带权限，继承父目录；Windows 到 Unix 用默认值；安全目录始终收紧 |
| system-config 里的宿主信息（`os`、`arch` 等） | 待 T0-10 定 | 运行时会自己重新上报的不用管；写死的由各自的所有者提供转换 |
| 版本类型不同 | — | 不改数据，也不拦。full 的备份放到 lite 上：要容器的应用、用户服务应用运行不了，同时只能运行一个 Agent。它们的数据照样恢复，检测时列出来告知（owner，N3） |
| T0-2 查出来的其它绝对路径 | 各自的所有者 | 按查到的补 |

文件名不在这张表里：导入不改名（owner，N4）。名字的兼容性在写入时和导出时就保证了（§3.14），导入前由 `inspect` 再确认一遍本机放得下。

不转换、只提示的：Agent 工作区里与系统有关的内容（`node_modules` 里编译过的模块、虚拟环境），换系统后要 Agent 自己重建。

### 3.9 重置

目标状态：程序文件不动，数据和身份都没有，节点以未激活状态启动（3182）。

1. 取锁，停服或确认已停。客户端只给一个确认提示（owner，Q5）。
2. **强制备份身份文件**（节点已激活时）：生成一份 `level = identity` 的备份，内容是 §2.1 表里前五行（身份、设备私钥、启动配置、Zone 文档、证书和 DNS 凭据）。位置由 `--identity-backup` 指定，默认是发起者主目录下的 `buckyos_backup/`（以 sudo 运行时取调用者的主目录），目录名 `BuckyOS-Identity-<zone 主机名>-<时间>/`。写不成功就不往下做。结果里给出位置。
3. 写重置记录 `<root>/.node-updater/reset.json`。
4. **先删身份**（`etc/node_identity.json`、`security/`、`local/identity/`、其余激活产物），再删 §3.3 导出范围内的其它内容，加上 `logs/`、`data/cache/` 里不属于程序文件的部分、应用容器和实例卷（T0-4）。
5. 有 `.buckyos_installer_defaults/` 就按安装器的规则重新播种，没有就写未激活的 `node_gateway_params.json`（§2.4）。
6. 删除重置记录；带了 `--start-after` 就启动。

中途重启：身份先删，所以 BuckyOS 以未激活状态启动；重置记录还在，`status` 报告未完成，再跑一次 `reset` 做完。重置不要求是 owner（§3.10）。第一版 `import` 不接受 `identity` 级的备份；它是留给用户的保底，以后支持“只恢复身份”时直接可用。

### 3.10 账号校验

- 客户端：`inspect` 返回备份的 owner DID 和公钥。当前身份的 `did:bns:<名字>` 和公钥都一致才继续。不一致时，如果钱包里别的身份对得上，提示先切换过去；都对不上就说明不能导入，并显示备份属于谁。Zone 的其他成员、管理员不能恢复（owner，Q3）。
- 证明：客户端让用户输入口令，用 `sign_json_with_active_did` 对下面的内容签名，写到临时文件，路径传给 `--owner-proof`：

  ```json
  { "purpose": "buckyos.backup.restore", "backup_id": "…", "zone_did": "…", "owner_did": "…", "iat": 0, "exp": 0 }
  ```

  `exp` 不超过 10 分钟。`node_updater` 用 `payload/etc/node_identity.json` 里的 `owner_public_key` 验签，核对 `backup_id` 和 `zone_did`。不过就返回 `owner_mismatch`。
- 命令行：`--skip-owner-check` 留给没有客户端的场合（Linux、开发、测试）。客户端从不传它。
- 导出：客户端在导出前读本机节点的 owner（`status` 返回），与当前身份不一致就不让导出，提示切换身份，免得导出一份自己恢复不了的备份。命令行导出不做这个限制，`exported_by` 只是记录。
- 重置不要求是 owner：一台机器上留着别人的 Zone 时也得能清掉。

### 3.11 恢复后的验收：对外发布过的地址

导出时离线生成 `verify/checklist.json`。每一类由拥有数据的服务提供库函数，读导出的那份数据（K3）：

| 类别 | 所有者 | 地址 | 预期 |
| --- | --- | --- | --- |
| 分享链接 | nfs-server | `https://share.<zone>/s/<token>/meta` | 有效的：200，对象 ID 与记录一致（设了密码的返回“已锁定”也算可用）。已过期、已撤销的：记录在案，预期不可用 |
| Public | nfs-server | `https://public.<zone>/<路径>` | 200，大小一致 |
| `/ndn/` | nfs-server | `https://<zone>/ndn/<objid>`，取两个公开桶里绑定的根 | 200 |
| HomeStation | homestation | `https://<zone>/home/<用户>`、`/feed`、每个公开对象的 `/objects/<id>` | 200，对象数量一致 |
| AIWS 发布 | aiworkspace | 每个发布（含旧名）的地址，形式待 T0-12 | 200 |

清单里有可用的 token，和 filedb 一样敏感。数量很大时全部都测，并发访问。

这五类地址预期都由系统服务提供，与版本类型无关（T0-13 顺带确认）。如果有哪一类在本机的版本类型上不提供，`verify` 把它单列成“本机不提供”，不算恢复失败（N3）。

`verify` 在节点启动后运行，两遍：

- `--via local`：连 `127.0.0.1:443`，按 Zone 主机名验证书。**这一遍全部通过才算恢复成功。**
- `--via public`：照系统解析去连（多半经过 SN）。单独报告；DNS 和 SN 的切换需要时间，失败时提示稍后重试，不算恢复失败。

结果给出每类的总数、通过数和失败的条目。启动后服务要一段时间才就绪，`verify` 自己等到各服务可用再开始，有上限。

### 3.12 客户端的界面流程

入口：

- 设置页“这台电脑”一组加一行“备份与恢复”，进新页面 `/setting/node-backup`（`/setting/backup` 是助记词备份，不要混用；文案用“本机 BuckyOS 的备份”与“备份身份”区分）。页面显示本机节点的状态（没装 / 未激活 / 已激活：Zone、owner）、上次备份的位置和时间、两个动作。
- 首页 [FirstZone.tsx](../../BuckyOSApp/src/features/home/FirstZone.tsx)：本机节点未激活时，在“激活”旁边加“从备份恢复”。

导出：

1. 当前身份不是本机节点的 owner：提示切换，结束。
2. 说明：导出期间 BuckyOS 会停止，Zone 暂时访问不了；备份是一个没有加密的普通文件夹，里面有这台设备的私钥和全部数据，可以用自己的工具再处理（压缩、加密、上传到 NAS），保管时当它是一块硬盘。
3. 选目录。一个勾选：“导出后保持停止（准备迁移到另一台电脑时勾上）”，默认不勾（owner，Q8）。调 `export --dry-run`，显示大小、目标盘剩余空间、预计时间；不够或文件系统不行就在这里拦住。有不合规的名字也在这里拦住：列出路径和原因，说明要先在 Files 里改名或删除（Agent 工作区里的可以让 Agent 处理）再来。这时 BuckyOS 还没有停。
4. 进度页：阶段、已完成 / 总量、取消。
5. 结果页：备份的位置和大小，BuckyOS 是否已经重新启动；失败时显示原因，说明需要重新导出。

恢复：

1. 选目录（选到上一级、里面有多份备份时列出来让用户挑）。调 `inspect`，显示：哪个 Zone、谁的、什么时候在什么系统上导出的、导出版本 → 本机版本、大小、要做的转换、在本机运行不了的应用（只是告知，数据照样恢复）、警告。不能恢复时显示原因（太新就提示升级本机的 BuckyOS）。
2. 账号比对（§3.10）。
3. 本机是空节点：确认 → 输入口令 → 导入进度 → 启动 → 验收 → 结果页（本机一遍的结果必须全过；外网一遍单独显示）。
4. 本机已激活或有残留数据：进三步向导。
   1. 备份当前系统（走导出流程）。可以直接跳过。
   2. 重置：一个确认提示，说明会删除什么、身份文件会先备份到哪里。开始前检查要导入的那份备份已经通过 `inspect`。
   3. 导入（同第 3 步）。

其它：

- 操作进行中，客户端自己把托盘显示成“维护中”，启动、停止、重启不可点。这是客户端的状态，不改 node_daemon。
- 退出客户端时如果有操作在进行，先确认。客户端异常退出不影响 `node_updater`。
- 客户端启动时调 `status`：有未完成的导入或重置，就提示用户并带到对应页面重新做；这时首页的“激活”入口不可用。导出没做完不需要提示，它不留下任何状态。
- 窗口是 400×800，页面按这个宽度做。
- 迁移到新电脑的提示：同一个身份不能在两台机器上同时运行，新机器恢复成功后旧机器不要再启动。

### 3.13 权限

- macOS、Windows（有客户端的两个平台）：以客户端的用户身份直接运行 `node_updater`，预期不需要提权（T0-1 核对）。数据区读写不了时，结果里说明是哪个路径，客户端显示出来。
- Linux：`sudo <root>/bin/node-updater/node_updater …`。客户端在 Linux 上只在 `<root>` 可写时（开发安装）直接可用，否则显示这条命令。不引入 pkexec。

### 3.14 文件名：从源头管

owner 的要求（N4，原话在 §9.2）：文件名的兼容性从源头解决，BuckyOS 创建的文件、允许用户写入的文件都要认真控制。所以备份和导入都不改名、不转义，要做的事在写入的那一头。

**规则。** 一个名字指路径里的一段。内容是我拟的，owner 让按我的经验定（P1）：

| 编号 | 规则 | 不满足时哪里出问题 |
| --- | --- | --- |
| R1 | 不为空，不是 `.`、`..`，不含 `/`、`\`、空字符 | `/` 和空字符所有系统都放不下，`\` Windows 放不下（现有检查） |
| R2 | 不含 `< > : " ? *`、竖线和控制字符 | Windows 放不下 |
| R3 | 不以空格或 `.` 结尾 | Windows 会悄悄去掉，变成另一个名字 |
| R4 | 去掉扩展名后不是 Windows 的设备名：`CON`、`PRN`、`AUX`、`NUL`、`COM1`–`COM9`、`LPT1`–`LPT9`，不分大小写 | Windows 放不下 |
| R5 | UTF-8 不超过 255 字节 | Linux、macOS 的上限。Windows 按 UTF-16 算 255 个单位，更宽，所以 Windows 上能建出别处放不下的长名字（现有检查） |
| R6 | 是 Unicode 的 NFC 形式 | macOS 的应用常把名字写成 NFD：带重音的拉丁字母、日文的浊音假名拆成两个码位。看起来一样的名字到 Windows、Linux 上是另一个名字，按路径记下来的引用对不上 |
| R7 | 同一个目录下，没有另一个只差大小写或只差规范化形式的名字 | macOS、Windows 默认不分大小写，两个文件只能留下一个 |
| R8 | 整条路径的长度 | Windows 默认上限 260 个字符。限不限、限多少等 T0-11 实测：各个运行时（Rust、Deno、Python、SQLite、Docker 挂载）对长路径的支持不一样 |

**一个函数，两种语言。**

- Rust 版放 `buckyos-api`（新模块 `portable_name.rs`）。`check(name)` 返回违反了哪几条。`fix(name)` 给出修正后的名字：不允许的字符换成 `_`，去掉结尾的点和空格，设备名后面加 `_`，转成 NFC，超长时保留扩展名截短。
- TS 版放 websdk，两边跑同一份测试向量（做法同 `media_meta.rs` 与 `file_meta.ts`）。
- R7 要看同目录下的其它名字，由调用方把兄弟名字交给函数。宿主是 macOS、Windows 时文件系统自己就不允许，只有 Linux 上要多读一次目录。
- R6 需要 Unicode 规范化，Rust 标准库没有。`unicode-normalization` 已经在 `Cargo.lock` 里（间接依赖），直接依赖它是新增依赖，owner 已同意（P4）。

**只管新名字。** 新建、上传、建目录、重命名和复制移动的目标名、解压出来的名字，用新规则。按名字找已有的东西（列目录、读、删、重命名的源名字）继续用现在的宽松检查。原因见 §2.6：已有的不合规文件要能看见、能打开、能改名，用户才有办法把它改好。

**各入口怎么处理不合规的名字**（我定的，owner 让按我的经验定，P2）：

- 用户自己输入名字的地方（新建、重命名）：拒绝，说明是哪个字符或哪条规则。界面在输入时就提示。
- 名字是成批带进来的（上传文件和文件夹、解压、下载、消息附件、Agent 工具从网址或标题拼出来的名字）：用 `fix` 修正后写入，在操作结果里说明哪些名字被改了。为了一个名字让整批上传失败不值得。
- Agent 的文件工具建新文件：拒绝并把原因返回给模型，让它换一个名字。
- nfs-server 的“电脑目录”（宿主机自己的文件，不在 Zone 的数据区里）不套这条规则。

**管不到的写入和存量。** Agent 用命令跑的程序、应用自己写的数据、SMB 客户端写的文件，BuckyOS 在写入时拦不住；规则生效之前已经存在的文件也可能不合规。这些在导出时查出来（§3.5 第 4 步），用户在系统运行的时候把它们改名或删掉，再导出（做法同上，P3）。在系统里改名，分享和各种记录跟着走；在导入时改名，引用就断了。

规则在三个环节的用法：

| 环节 | 用规则做什么 |
| --- | --- |
| 写入（各入口） | 新名字要满足全部规则 |
| `export`、`export --dry-run` | 范围内每个名字要满足全部规则，否则 `unportable_names` |
| `inspect`、`import` | 只看本机放不下的：Windows 是 R1–R4、R7、R8，macOS 是 R5、R7，Linux 是 R5 |

## 4. 任务

每个任务完成时：跑相关测试，更新本文末尾的实施记录。遵守 [AGENTS.md](../AGENTS.md)：不做旧版本兼容，新增代码尽量少，新依赖先问 owner。

### 4.1 T0 核对（先做，结果可能改动 §3）

| 编号 | 核对什么 | 影响 |
| --- | --- | --- |
| T0-1 | Windows、macOS、Linux 安装包装出来的 `<root>` 和安全目录的属主与权限；客户端的用户能否读写全部数据区；`node_updater` 在三个平台的安装包里都在 | §3.13 |
| T0-2 | 持久化数据里的绝对路径：三个平台的 system-config、`executor` 执行记录、filedb 的 `source_path`、`fs_daemon.json`、AIWS 库、`etc/` 里的网关配置 | §3.8 的转换表 |
| T0-3 | `local/`、`data/var/` 下每个子目录是谁的、换一台机器或换系统恢复有没有问题（kmsg、executor、task-manager local 分区、网关状态、`root_pkg_env`） | §3.3 的范围 |
| T0-4 | 应用实例卷怎么命名、带什么标签；`node_stop` 之后还剩什么 | 重置要不要清卷（U9） |
| T0-5 | 哪些路径的属主不是 node_daemon 的运行用户（host 账号写的文件） | U5 |
| T0-6 | 两个公开桶里绑定的根能否用 `bucket_store` 离线列出 | §3.11 的 `/ndn/` |
| T0-7 | node_updater 链接 `nfs_server`、`homestation` 的库会带进多少依赖；太重就把清单函数放到更小的地方 | K3 |
| T0-8 | reader 以 `payload/` 为根干跑时，哪些 reader 会去读根以外的路径 | U6 |
| T0-9 | 恢复后 node_daemon 重新部署应用：包在本地 repo 里是否齐全，哪些镜像要联网拉；换了系统或架构后它会不会自己取对应平台的包 | §7 |
| T0-10 | **换宿主的数据面：** system-config 里的 `os`、`arch` 是哪些键，换宿主后是否自己更正；有没有别的值写死了平台（包名的平台前缀、容器还是原生的选择、设备信息） | §3.8；可能新增转换 |
| T0-11 | **换宿主的存储面：** macOS 上写的 sled 库、SQLite、named store 目录，在 Windows 上能不能原样打开；named store 的文件名在不分大小写的文件系统上有没有冲突；没有权限时建链接的表现。**Windows 的长路径：** 默认的 `<root>` 下，超过 260 个字符的路径在 node_daemon、各服务、Deno 工具、SQLite、容器挂载里各是什么表现，据此定 R8 限不限、限多少（§2.6 有本机的数字） | §3.8、§3.14 的 R8；V2 能否成立 |
| T0-12 | HomeStation 和 AIWS 对外发布的地址有哪些形式，能否离线列出 | §3.11 |
| T0-13 | system-config 里哪些应用、服务要容器或属于用户服务应用（full 放到 lite 上运行不了的）；五类对外地址是不是都由 lite 上也运行的系统服务提供 | §3.6 的告知内容；§3.11 |
| T0-14 | **文件名：** 清点所有把外来字符串变成数据区里文件名的入口（§2.6 的表是起点，补上 AIWS、HomeStation、repo、SMB 等），每个入口现在怎么检查；用 §3.14 的规则扫 macOS、Windows、Linux 各一个用过一段时间的真实 Zone，统计不合规的名字各有多少、从哪个入口来的 | F2–F5 的范围；§3.14 的入口处理 |

T0-10、T0-11 直接决定 V2 做不做得通，最先做：在 macOS 测试机上建一个真实的 Zone，把数据区原样拷到 Windows 上的空节点，看能启动到哪一步。

### 4.2 U：node_updater（`src/kernel/node_updater/`）

| 编号 | 任务 | 完成标准 |
| --- | --- | --- |
| U1 | 命令行骨架：§3.4 的六个子命令、结果的新状态、进度输出、取消 | 现有三个子命令的参数和结果不变，`installer_contract` 测试原样通过 |
| U2 | 范围：构建时从 `bucky_project.yaml` 取程序文件清单；实现 §3.3 的导出范围和“导入时保留本机的”名单 | 单测：给一棵假的 root，列出的范围与表一致；程序文件一个都不在里面 |
| U3 | 备份格式：`backup.json`（含 `level`）、索引、payload 路径与原路径相同（不转义）、只新建不覆盖、链接只进索引、保留 mtime | 单测：含链接、空目录、非 ASCII 名字的树，导出再读回逐项相等；把备份目录里所有文件的权限和时间改掉，读回结果不变 |
| U4 | `export`：§3.5 全流程，含不停服的 `--dry-run`、名字校验（F1 的函数）、空间和文件系统检查、WAL、回读校验、核对没被改过、自检 | 集成测试：用 `readers/tests.rs` 的夹具建一个有 system-config 和 SQLite 的 root，导出后源数据逐字节不变；中途取消、复制期间改动一个源文件，目录里都没有 `backup.json`，后者返回 `source_changed`；数据区里放一个不合规的名字，`export` 和 `--dry-run` 都返回 `unportable_names` 并列出它，`--no-validate` 能导出且记 `validated: false` |
| U5 | 属主与权限：导出记录 mode 和属主名（Unix）；导入到 Unix 时，属主是源节点运行用户的换成本机的运行用户，属主是 host 账号的换成本机同名账号（没有就用运行用户并警告），来源没有权限信息时用默认值；导入到 Windows 时继承父目录的 ACL；安全目录在各平台都收紧（复用 `unix_permissions.rs`、`windows_permissions.rs`） | 单测（unix、windows 各一组）+ T0-5 的结论落到规则里 |
| U6 | `inspect`：§3.6。给 reader 的上下文加“数据里的路径前缀 → 实际位置”的换算，只在读持久化绝对路径的地方用，要认得另一种系统的路径写法 | 单测：完好的备份、缺 `backup.json`、索引被改、归属被改、schema 比本机新、比本机旧、来自另一种系统的备份、`validated: false` 且含本机放不下的名字的备份，各返回对应结果 |
| U7 | `import`：§3.7，含空节点判定、导入记录、写入顺序、失败回到空节点、最后写 `node_identity.json`、完成记录 | 集成测试：导出 → 建空 root → 导入，数据区逐文件相等（转换改动的除外）；在复制、转换、migrate 各注入一次失败，root 回到导入前的样子；模拟进程被杀后 `status` 报告未完成、此时没有 `node_identity.json`，再次 `import` 能成功 |
| U8 | 导入转换钩子：`readers.toml` 加可选字段并在 `build.rs` 里校验；实现 §3.8 表里的各项（T0-10 定下来的那一项视结果而定） | 单测：换一个 root 路径导入、把 Unix 路径的备份导入到 Windows 写法的 root（反过来也测），会话登记指向新路径，reader 校验通过；`<root>` 外的会话被标成不可达 |
| U9 | `reset`：§3.9，含 `identity` 级备份的生成 | 集成测试：重置后 `import` 的空节点判定通过；身份备份里的文件与重置前逐字节相同，`inspect` 认得它是 `identity` 级；身份备份写不成功时什么都没删；中断后重跑能做完；程序文件不变 |
| U10 | `verify`：读清单，两种连法，并发访问，汇总 | 用本机起的假 HTTPS 服务测通过、404、对象不一致三种情况 |
| U11 | `status`：锁是否被占、有没有未完成的事务 / 导入 / 重置、节点的 owner 和 Zone（读 `node_identity.json`）、是不是空节点 | 单测 |
| U12 | 旧版本数据的测试：加一个只在测试里启用的 reader，把“旧 schema”的夹具转换成当前格式，证明“旧版本导出 → 新版本导入”这条路是通的；再加一个 schema 比本机新的夹具，证明会被拒绝且本机不改动 | 这两条进 `cargo test -p node_updater` |

### 4.3 K：节点侧

K1（node_daemon 启动守卫）已取消（owner，Q9），编号不再使用。

| 编号 | 任务 | 落点 | 完成标准 |
| --- | --- | --- | --- |
| K2 | Windows：停服之后再启动，计划任务和启动项要回来（停服改成停用而不是删除，或者启动时重建，取改动小的） | `src/kernel/buckyos-api/src/node_control.rs` | 在 Windows 上停 → 启 → 重启电脑，node_daemon 自动起来 |
| K3a | nfs-server 提供离线函数：给 filedb、桶索引和 `srv/publish` 的位置，返回分享链接（含 token、状态、对象 ID、是否设密码）、Public 文件、两个公开桶里的根。token 的算法只保留一份 | `src/frame/nfs_server/src/share/`、`ndn/` | 单测：与在线接口给出的链接相同 |
| K3b | homestation 提供离线函数：列出每个用户的公开页面和公开对象 | `src/frame/homestation/src/` | 单测 |
| K3c | aiworkspace 提供离线函数：列出每个发布及其别名的地址 | `src/frame/aiworkspace/store/src/` | 单测 |
| K4 | `Node Updater 设计.md` 的每周 review 步骤加四条：新增的持久化数据是否落在导出范围内；是否新增了持久化的绝对路径或宿主信息（要补导入转换）；是否新增了对外发布的地址（要进验收清单）；是否新增了往数据区写文件的入口（新名字要过 §3.14 的规则） | `product/buckyos_desktop_installer/` | — |

### 4.4 A：BuckyOSApp

| 编号 | 任务 | 完成标准 |
| --- | --- | --- |
| A0 | K2 合入后重新拷贝 `node_control.rs`（保留文件头说明的本地改动） | `cargo test` 通过 |
| A1 | 加 `tauri-plugin-dialog`（owner 已同意，Q7），只在桌面端的 capability 里开放选目录 | 三个桌面平台能弹出系统的选目录窗口 |
| A2 | Rust 模块 `src-tauri/src/node_backup/`（`#[cfg(desktop)]`）：找到 `<root>/bin/node-updater/node_updater`、安全目录、edition；起子进程（Windows 不弹控制台窗口）；把进度行转成事件 `buckyos://node-backup-progress`；写 `cancel`；读结果。命令：`node_backup_status`、`node_backup_plan_export`、`node_backup_export`、`node_backup_inspect`、`node_backup_import`、`node_backup_reset`、`node_backup_verify`、`node_backup_cancel`。按 §2.3 说的四处登记，手机端不登记 | 单测：用一个假的 `node_updater` 脚本覆盖成功、失败、取消、进程中途消失 |
| A3 | owner 证明：复用 `load_active_signing_key`，签 §3.10 的内容，写临时文件，用完删除 | 单测：签出来的 JWT 能被 owner 公钥验过，字段齐全 |
| A4 | 页面：`/setting/node-backup`、导出流程（含“导出后保持停止”）、恢复流程、三步向导、首页的“从备份恢复”。复用 `ConfirmDialog`、`InputDialog`、`ScanDevice.tsx` 的进度条写法 | vitest：账号比对的各个分支、向导的状态机、`inspect` 各种结果对应的界面 |
| A5 | 托盘：`ServiceStatus` 加“维护中”，由客户端在自己发起的操作期间设置，期间禁用启动 / 停止 / 重启 | 现有托盘测试补用例 |
| A6 | 记住上次备份的位置和时间（按账号，`tauri-plugin-store`）；启动时调 `status`，有未完成的导入或重置就提示并带到对应页面，同时禁用首页的“激活” | vitest |
| A7 | 文案：9 种语言 | `translations.test.ts` 通过 |
| A8 | 文档：`doc/当前需求文档.md` §9.5 的设置分组、`doc/托盘图标需求.md`、`doc/test/` 加这三条流程 | — |

### 4.5 D：文档、手册、发布

| 编号 | 任务 |
| --- | --- |
| D1 | `product/buckyos_desktop_installer/Node Updater 设计.md` 增加“导出与导入”一章：格式、范围、流程、结果状态、换宿主的转换 |
| D2 | `doc/key data.md`、`doc/path_usage.md` 的备份段落指向新命令；说明 `etc/backup.py` 只管身份文件，与 `identity` 级备份的关系 |
| D3 | 按 AGENTS.md 的 cmd_skills 联动表检查 `buckyos_admin`（新增了命令行，要写怎么导出、检测、恢复、重置）和 `buckyos_dev_release` 的 `references/releases.md`（`--identity` 的输出有没有变） |
| D4 | `readers.toml` 的 `[review]`：本次改了登记字段，按流程更新 |
| D5 | 发布顺序：websdk（文件名规则的 TS 版）先推，buckyos 的 Desktop 和 Agent 工具依赖它；buckyos（node_updater、node_control、三个服务的离线函数）先于客户端发；客户端依赖新命令，最后发。客户端遇到没有这些子命令的旧 `node_updater` 时提示先升级本机的 BuckyOS |

### 4.6 F：文件名规则（owner，N4；设计在 §3.14）

这一组不依赖备份和恢复的其它任务，可以单独先做。

| 编号 | 任务 | 落点 | 完成标准 |
| --- | --- | --- | --- |
| F1 | 规则函数：`check`、`fix`、给了兄弟名字时查 R7；TS 版；共用的测试向量。NFC 用 `unicode-normalization`（owner 已同意，P4）。规则写进 [path_usage.md](../doc/path_usage.md) | `src/kernel/buckyos-api/src/portable_name.rs`；websdk | 向量覆盖每条规则的正反例；`fix` 之后再 `check` 必过；`fix` 不改合规的名字；Rust 和 TS 跑同一份向量 |
| F2 | nfs-server：新名字用规则函数，按名字找已有的东西保持 `validate_name`；成批带入的入口（上传文件和文件夹、解压、复制时自动起的名字）修正并在结果里报告；Linux 上查 R7；“电脑目录”不套 | `src/frame/nfs_server/src/`（`fsutil.rs`、`mutate.rs`、`copy.rs`、`archive/`） | 单测：新建、重命名成不合规的名字被拒绝并带原因；上传不合规的名字被修正，结果里有新旧对照；已有的不合规文件能列出、读取、删除、改成合规的名字 |
| F3 | 界面：Desktop Files 的 `entryNameSchema`、websdk `ndm_client` 的 `validateName` 换成 TS 版；输入时提示原因；上传结果里显示被改的名字；文案按 Desktop 现有的语言补齐 | `src/frame/desktop/src/app/filebrowser/`；websdk | e2e：输入 `a:b` 时有提示且不能提交 |
| F4 | 其它 Rust 入口换成同一个函数：`download_mgr::sanitize_filename`、`tg_tunnel::sanitize_file_name`，以及 T0-14 清点出来的 | control_panel、msg_center 等 | 单测：中文、日文的附件名保留下来；带 `:` 的下载名被修正 |
| F5 | Agent：`agent_tool` 的文件工具建新文件时检查，原因返回给模型；`tools/buckyos-agent` 里从网址、标题拼文件名的地方用 TS 版 `fix`（`site` 的 fixtures 等）。按 AGENTS.md 的 cmd_skills 联动表检查受影响的手册 | `src/frame/agent_tool/src/`；`src/tools/buckyos-agent/` | 单测；`deno test -A lib/ commands/` |

## 5. 实施顺序

| 阶段 | 内容 | 可以进入下一步的条件 |
| --- | --- | --- |
| 1 | T0 全部（T0-10、T0-11 最先）；F1；U1–U4、U6、U11 | 三个平台上命令行都能导出一个真实 Zone，`inspect` 通过，源数据不变 |
| 2 | U5、U7–U9、U12 | **命令行跑通“macOS 导出 → Windows 导入”，节点能启动、能登录、文件和消息都在**（V2 的命令行部分）；V3（单测部分）、V4、V5、V6、V8、V9、V10 通过 |
| 3 | K2、A0–A8 | macOS、Windows 客户端全流程，V7 通过，V2 用客户端再跑一遍 |
| 4 | K3a–K3c、U10 | V1、V2 带上验收清单全过 |
| 5 | D1–D5、V11、V13 | 全部验收项 |

阶段 3 和 4 互不依赖，可以并行。阶段 4 完成之前，“分享过的地址可用”靠手工抽查。

F2–F5 与阶段 2–4 并行，阶段 5 之前做完。它们做完之前，不合规的名字只在导出时被查出来，写入时还拦不住。

## 6. 验收

| 编号 | 场景 | 预期 |
| --- | --- | --- |
| V1 | 同一台机器、同一版本：建几个分享（文件、文件夹、带密码、已过期各一个），往 Public 放文件，发一条 HomeStation 动态，发布一个 AIWS 实体，公开一个 `/ndn/` 对象 → 导出 → 重置 → 导入 → 启动 → `verify` | 本机一遍全过；登录、消息、文件、Agent 会话、AIWS 工作区都在；客户端能自动登录这个 Zone |
| V2 | **换宿主：macOS 导出 → Windows 恢复**（V1 的数据）。再做 Windows → macOS、Linux → Windows、Linux → macOS | 同 V1；外网一遍在 SN 切换完成后通过；会话登记指向新路径；每个文件的名字和内容与导出前相同；没建成的链接、运行不了的应用都列在结果里；node_daemon 部署的是本机平台的包 |
| V3 | 旧版本导出、新版本导入 | 单测 U12 通过。等有了两个相邻的正式版本，再用真实安装包跑一遍 |
| V4 | 新版本导出、旧版本导入 | `inspect` 报不支持并提示升级；`import` 拒绝，本机不改动 |
| V5 | 账号不符：换一个身份去恢复；改 `backup.json` 里的 owner；用别的密钥签证明 | 三种都被拒绝，本机不改动 |
| V6 | 故障：导出时目标盘写满、拔盘；导入时复制、转换、migrate 各失败一次 | 导出：源数据不变，目录里没有 `backup.json`。导入：回到空节点 |
| V7 | 客户端（macOS、Windows）：导出（勾和不勾“保持停止”各一次）；空节点上恢复；已激活节点上走三步向导；操作中退出客户端再打开 | 与命令行结果一致；托盘显示维护中；勾了的导出结束后服务是停的 |
| V8 | 中途重启：导出进行中重启电脑；导出进行中手工把服务启动；导入进行中重启电脑；重置进行中重启电脑 | 导出：BuckyOS 正常自动启动（Windows 上开机自启还在），目录里没有 `backup.json`，重新导出成功；手工启动的那次返回 `source_changed` 或 `not_stopped`。导入：BuckyOS 以未激活状态启动，客户端提示未完成，重新导入成功。重置：再跑一次做完 |
| V9 | 非空节点：卸载后重装（身份和数据还在）直接导入 | `not_empty`，列出残留；重置后可以导入；重置生成的身份备份在提示的位置 |
| V10 | 不该导出的没导出、不该覆盖的没覆盖 | 备份里没有程序文件、日志、缓存；导入后 `machine.json`、`product.json`、`desktop_runtime.json` 还是本机的 |
| V11 | 版本类型不同：lite 导出 → full 恢复；full 导出 → lite 恢复 | 都能恢复；后者在检测时列出运行不了的应用，这些应用的数据逐文件都在，恢复后其余功能正常 |
| V12 | 备份目录被别的工具处理过：用同步工具拷到另一块盘（权限、时间都变了）再恢复；拷坏一个文件再恢复 | 前者正常恢复；后者 `inspect --deep` 和 `import` 都指出是哪个文件 |
| V13 | 文件名：在 Files 里新建、重命名成带 `:` 的名字；上传一个带 `?` 的文件和一个 NFD 名字的文件；让 Agent 用文件工具建一个叫 `aux.txt` 的文件；在数据区里手工放一个带 `:` 的文件（Linux 或 macOS 上），然后导出；把它在 Files 里改成合规的名字再导出；用 `--no-validate` 导出的含 `:` 名字的备份拿到 Windows 上恢复 | 新建、重命名被拒绝并说明原因；上传的被修正，结果里有新旧对照；Agent 收到原因后换了名字；手工放的文件在 Files 里看得见、能改名；第一次导出在停服之前就报 `unportable_names` 并列出它，改名后导出成功；Windows 上 `inspect` 报 `unportable_names`，本机不改动 |

环境：命令行场景在开发机和 PVE 的 Linux VM 上跑；macOS、Windows 用测试 VM。真实 Zone 上没跑过的项目，实施记录里如实写“未验证”。

## 7. 不做的事和已知情况

- 备份不加密（owner，Q2）。
- 第一版只有全量备份（owner，Q1）；不做断点续传、定时、远程存放、同一目录就地更新。
- 应用实例卷和 AgentRoot 的 `.cache/` 不带：依赖缓存要重新下载，Agent 浏览器的登录状态会丢。镜像由 node_daemon 重新准备，没有离线镜像的第三方应用要联网（T0-9）。
- `<root>` 之外的东西不带：宿主机上的会话目录、链接指向的宿主文件夹。
- 换宿主系统后：Agent 工作区里与系统有关的内容要重建；Linux 上给 Agent 指定的宿主账号不带过去。
- 恢复保证数据都在，不保证每个应用都能运行（owner，N3）。full 的备份恢复到 lite 上，要容器的应用运行不了，数据在。
- 文件名（owner，N4）：导入不改名。BuckyOS 管不到的写入（Agent 用命令跑的程序、应用自己写的数据、SMB 客户端）在写入时拦不住，只能在导出时查出来，由用户改掉再导。F2–F5 做完之前，BuckyOS 自己的入口也还会放进不合规的名字。
- **没有启动守卫（owner，Q9）带来的情况：** 导入或重置没做完时，节点是“未激活但有半份数据”。客户端会拦住自己的激活入口并提示重做；别的设备上打开这台节点的激活页拦不住。真在这时激活了，要再重置一次才能恢复。备份本身不受影响。owner 已接受（N1）。
- 换了网络环境（比如从 NAT 后面搬到有公网 IP 的机器）时，设备文档里的 `net_id` 还是旧的，改它要 owner 签名，不在本文范围。
- 同一个身份在两台机器上同时运行会互相抢 SN 上的地址。本文只做提示，不做检测。
- 导出期间 Zone 不可用，时间与数据量成正比。

## 8. 替 owner 选的做法

| 编号 | 做法 | 理由 |
| --- | --- | --- |
| S1 | 备份是平铺的目录，不是单个压缩包 | owner 说的是“选一个目录”，并且要让别的工具能继续处理 |
| S2 | payload 里的路径与原路径相同，不转义；写的时候只新建不覆盖；恢复只认索引 | owner 定了文件名从源头管（N4），备份这一层就不需要再有一套转义。合规的名字在 exFAT / NTFS 上都放得下 |
| S3 | 在用户选的目录下新建一个带 Zone 名和时间的子目录 | 免得把文件摊在桌面上；同一个盘可以放多份。代价是重复导出时同步工具要整份重传，就地更新留到以后 |
| S4 | 范围照覆盖安装：`data/var`、`local/` 的运行状态也带 | owner 的定位是“更安全的覆盖安装”；同机恢复时登录状态、队列都在。换机器、换系统的问题由 T0-3 逐项处理 |
| S5 | 导出前用当前版本的 reader 校验一遍，默认通不过就不导 | owner：导出成功必须能恢复 |
| S6 | 导出默认回读校验，结束前核对源数据没变 | 同上。多花一遍读盘的时间 |
| S7 | 导入只有“完整恢复”和“回到空节点重来”两种结局 | 与 owner 对导出的处理一致：中断了就从头来 |
| S8 | owner 证明在 `node_updater` 里验，不只在界面上比对 | 成本很小，规则才是真的；命令行另有显式的跳过开关 |
| S9 | 停服、启动由 `node_updater` 调 `node_control` 来做 | 一个进程做完；命令行和客户端同一条路 |
| S10 | Linux 不做客户端提权，给命令 | Linux 没有客户端发行包 |
| S11 | 手机端不出现入口 | 手机上没有本机节点 |
| S12 | 入口叫“备份与恢复（本机 BuckyOS）”，路由 `/setting/node-backup` | 与已有的“备份身份”区分 |
| S13 | 重置前的身份备份用同一种备份格式的 `identity` 级，不调 `etc/backup.py` | owner 说可以有多个级别；用户机器上不一定有 Python；以后“只恢复身份”直接可用 |
| S14 | 导入的写入顺序是数据在前、身份最后；重置的删除顺序是身份在前 | 不加守卫的前提下，中途重启时节点总是以未激活状态起来，不会带着半份数据当成已激活的 Zone 运行 |
| S15 | AgentRoot 的 `.cache/` 不导出 | 与容器形态下不带实例卷一致；浏览器的登录状态换系统后本来也用不了 |
| S16 | 网络（`web3_bridge`、`bns_host`）不同的备份拒绝导入 | Zone 的身份是在那个网络上登记的 |
| S17 | 文件名规则的内容是 §3.14 的 R1–R8（owner：按我的经验，P1） | R2–R4 是 Windows 放不下的；R6、R7 是换到 macOS、Windows 后会丢文件或对不上引用的；早期用户里日文、带重音的名字常见 |
| S18 | 规则只管新名字，已有的名字照旧能列出、打开、改名 | 否则存量的不合规文件会从 Files 里消失，用户没法改好它 |
| S19 | 用户自己输入的名字不合规就拒绝；成批带进来的自动修正并报告（owner：按我的经验，P2） | 输入时可以马上改；上传一万个文件因为一个名字整批失败不值得 |
| S20 | 管不到的写入和存量在导出时查，默认不导出；`--no-validate` 可以跳过（owner：按我的经验，P3） | owner：导出成功必须能恢复。在源机器上改名，引用跟着走。停服之前 `--dry-run` 就能看到清单 |
| S21 | 文件名规则的任务（F 组）放在本文里 | 换宿主恢复依赖它；它本身与备份无关，可以单独先做，要另立一份文档也行 |
| S22 | 版本类型不同导致某类对外地址在本机不提供时，`verify` 单列，不算恢复失败 | 从 N3 推出来的：数据在与能运行是两回事 |

## 9. owner 的答复

### 9.1 Q1–Q9 的答复（2026-11-30，原话）

| 编号 | 问题 | owner 的答复 | 落实 |
| --- | --- | --- | --- |
| Q1 | 是否接受不提供“只导配置和数据库”的选项 | 可以提供多个备份级别，不过第一个版本支持全量就好 | 清单加 `level`；第一版 `export` 只有 `full`（§3.2） |
| Q2 | 备份不加密 | 不加密，用户自己用其它的工具继续处理这个文件夹（比如增量上传到NAS） | 不做加密，也不再列为以后要做的事；备份目录对别的工具友好（§3.2 的规则、V12） |
| Q3 | 只有 Zone 的 owner 能恢复 | 好 | §3.10 |
| Q4 | 第一期只支持相同操作系统、相同 edition | 应支持不同host系统之间的互相恢复（buckyos的设计基本上是host无关的），这实际上是现在的核心需求（osx上空间不够了，导出到windows上继续跑） | 改成支持，并作为第一个验收场景（§0、§3.6、§3.8、T0-10、T0-11、V2） |
| Q5 | 重置直接删除，默认要求先备份、跳过要输入 Zone 名 | 有个提示就好了，可以强制备份一下身份文件 | 只留一个确认提示；重置前强制生成身份备份（§3.9） |
| Q6 | “分享的 URL”的范围 | 这些都算 | 五类都进验收清单（§3.11、K3a–K3c） |
| Q7 | 客户端新增 `tauri-plugin-dialog` | OK | A1 |
| Q8 | 要不要“导出后保持停止”的选项 | 嗯，给一个钩。 | `--leave-stopped`、界面上的勾选（§3.4、§3.12） |
| Q9 | 是否加 node_daemon 启动守卫 | 导出的时候如果重启，就走重头导出。导出成功必须要能恢复。所以重启后导出失败了，buckyos自动启动，用户再走停服务->导出的流程 | 不加守卫，K1 取消；导出结束前核对没被改过（§3.5）；导入、重置按同样的原则设计（§3.7、§3.9，见 N1） |

### 9.2 N1–N4 的答复（2026-11-30，原话）

| 编号 | 问题 | owner 的答复 | 落实 |
| --- | --- | --- | --- |
| N1 | 导入和重置也按“不拦、失败了重来”做。剩一个口子：没做完的这段时间里有人从别的设备打开激活页并激活，会在半份数据上建新 Zone，要再重置一次才能恢复。是否接受 | 好 | 接受，写进 §7；不加任何检查 |
| N2 | 重置前的身份备份放在发起者主目录下的 `buckyos_backup/`，客户端在提示里显示路径 | 好 | §3.9 |
| N3 | full 的备份恢复到 lite 的节点上，要容器的应用运行不了：允许并列出来，还是拒绝 | 不能启动没关系，有的时候只是想看到数据。 存在和能运行本来就是2个概念，正常工作的buckyos也有可能一个app运行不起来，但app数据都在 | 允许，不拦；运行不了的应用只是告知（§0 第 10 条、G12、§3.6、§3.8、V11）。由此推出的 S22 是我的理解 |
| N4 | 换宿主后本机放不下的文件名：导入时改名并列清单，还是遇到就拒绝恢复 | 这个要从源头解决，buckyos创建的文件或允许用户写入的文件，都应该认真的控制文件名的兼容性 | 两个选项都不用。导入不改名，备份不转义；新增文件名规则和各入口的改造（§2.6、§3.14、T0-14、F1–F5、V13）。规则内容、入口怎么处理、存量怎么办是我先定的，见 §9.3 |

### 9.3 P1–P4 的答复（2026-11-30）

owner 的原话：“P1-P3按你的经验，P4可以”。P1–P3 没有逐条看，按我的建议执行；实施中发现不合适的地方，记到实施记录里再提。

| 编号 | 问题 | 结论 | 落实 |
| --- | --- | --- | --- |
| P1 | 文件名规则的内容。R6（NFC）和 R7（同目录下不分大小写唯一）比“Windows 不允许的字符”管得宽；R8（路径总长）等实测 | 按我的建议：R1–R7 照做，R8 等 T0-11 | §3.14 的规则表、F1 |
| P2 | 写入时遇到不合规的名字：用户自己输入的拒绝并说明；成批带进来的（上传、解压、下载、附件）自动修正并报告 | 按我的建议 | §3.14、F2–F5 |
| P3 | BuckyOS 管不到的写入和存量数据：导出时查出来，默认不导出，用户在系统里改掉再导；`--no-validate` 可以跳过 | 按我的建议 | §3.5 第 4 步、§3.6、U4、U6、V13 |
| P4 | `buckyos-api` 直接依赖 `unicode-normalization` | 可以 | F1 |

## 10. 实施记录（2026-11-30 至 12-01，未提交）

基线：buckyos `94d47d0b2`、BuckyOSApp `7c778e4`、websdk `c8ca06e`。node_updater 核心由主会话写；F 组（Rust / TS 各一）、K3、客户端（含 K2）、T0 调查由并行子 agent 完成，主会话集成和复核。

### 10.1 完成情况

| 组 | 状态 | 落点 |
| --- | --- | --- |
| T0 | T0-2/3/4/5/6/7/9/10/12/13 做完；T0-11 只做了不动 Windows 的部分（格式跨平台、114 的名字扫描、R8 数字）；T0-14 清点了 Rust、TS 入口；**T0-1 没做** | 结论落进 §10.4 和代码 |
| U1–U12 | 全部实现 | `src/kernel/node_updater/src/backup/`（`mod`、`scope`、`live`、`status`、`export`、`inspect`、`import`、`convert`、`reset`、`verify`、`tests`），`main.rs`，`build.rs`（程序文件清单、安装默认文件、`convert` 登记），`readers.toml`，`readers/{mod,files,sql}.rs` |
| K2 | 已改，没在 Windows 上验证 | `buckyos-api/src/node_control.rs`：停服改为停用计划任务、保留 Run 启动项；启动先启用再运行 |
| K3a–c | 完成 | `nfs_server/src/backup_checklist.rs`（分享 token 只留 `ShareMgr::link` 一份）、`homestation/src/backup_checklist.rs`（抽出 `stream::display_page`）、`aiworkspace/store/src/backup_checklist.rs`；共享类型 `buckyos-api/src/backup_checklist.rs` |
| K4 | 完成 | `Node Updater 设计.md` 第 5 节 review 步骤第 5 条 |
| A0–A8 | 完成，没在 macOS、Windows 上跑 | BuckyOSApp：`src-tauri/src/node_backup/`、`tray.rs`、`node_control.rs`（重拷）、`src/features/nodeBackup/`、`src/pages/main/NodeBackup.tsx`、9 种语言、三份文档 |
| D1–D3 | 完成 | `Node Updater 设计.md` 第 8 节、`doc/key data.md`、`buckyos_admin` 的 `diagnosis.md` |
| D4 | **没做**：`readers.toml` 的 `[review]` 没更新。审计脚本列出自 `fb5eaf9` 以来很多别人改过的格式，那是每周 review 的范围；本次加了 `convert` 字段并修了 aicc reader（见 10.4 第 9 条），下次 review 要一并核对 | — |
| D5 | 顺序不变：websdk 先推（`portableName`、`ndm_client` 改名对照），buckyos 其次，客户端最后 | — |
| F1–F5 | 完成，有几处没改的入口（10.3） | Rust：`buckyos-api/src/portable_name.rs` + 向量 `tests/portable_name_vectors.json`；nfs-server `fsutil/mutate/copy`、control_panel `download_mgr`/`desktop_folder`、msg_center `tg_tunnel`、agent_tool `file_tools`/`path_utils`。TS：websdk `src/portable_name.ts`（以 `portableName` 命名空间导出）、`ndm_client.ts`；Desktop Files；`buckyos-agent` 的 `site`、`enhance_audio`。规则写进 `doc/path_usage.md` |

### 10.2 命令行（以代码为准）

- 新子命令的 `--security-root`、`--profile` 可省略：默认 `$BUCKYOS_SECURITY_ROOT` 或 `<root>/security`、`etc/product.json` 的 edition。`--result` 相对路径会先转成绝对路径。
- `verify` 另有 `--ca <pem>`（测试 CA 下的 Zone）、`--wait-secs`（默认 300）：在期限内反复请求没通过的地址，服务一个个起来也不会误报。带 `public cache` 备注的 `/ndn/` 条目失败只记警告。
- 结果 `status` 比 §3.4 多一个 `verify_failed`。用法错误（clap 报错，例如旧版 node_updater 不认识子命令）退出码 2、不写结果文件，客户端据此提示先升级。

### 10.3 要 owner 定的事

1. **（12-01 owner 定：导入时需要就让 owner 签名，已实施，见 10.8）** **设备文档的 `support_container`**（T0-10）：激活时写进 owner 签名的设备文档，导入改不了。full → lite：调度器把脚本应用也排成容器，lite 上起不来；lite → full：Docker 应用和其他用户的 Agent 落不了位。现在按选项 a 做：检测时在 `not_runnable` 里告知。另两个选项：b 调度器按“设备文档 ∧ 本机产品能力”判断（解决前者、解决不了后者）；c 恢复时客户端用 owner 密钥重签设备文档（客户端本来就要签恢复证明，是唯一能让 lite → full 恢复容器能力的办法）。
2. **（12-01 owner：2–4 按我的意见）** **分享 `/meta` 不返回对象 ID**（nfs-server 设计明确不对访客暴露），验收清单改为核对标题、创建时间、大小、条目数、是否要密码等字段，没有逐字做到 §3.11 的“对象 ID 一致”。要不要在 meta 里加 `obj_id`。
3. **`executor.owner_agents`**：换了目录或宿主系统就删掉，让 node_daemon 按本机重新生成；管理员加过的 env、ops、额外目录会丢，结果里给警告。也可以改成总是删。
4. **K2 之后**：托盘停服再重启电脑，Run 启动项会在登录时拉起 node_daemon，但保活计划任务仍是停用的，崩溃后不会被拉起，直到下一次 `node_start`。
5. **客户端**（子 agent 提的）：Linux 上要 sudo 时，签好的恢复证明文件在临时目录留到过期（10 分钟），因为命令要用户自己去跑；客户端新拷的 `node_control.rs` 带进了上游 10-27 的改动，Windows 默认根目录从 `%APPDATA%\buckyos` 变成 `C:\buckyos`；首页的“从备份恢复”放在“这台电脑”那一行下面（400 宽放不下“激活”旁边）。
6. **文件名入口**（子 agent 替 owner 定的，请过目）：
   - 用户输入的 NFD 名字不拒绝，直接转 NFC（用户看不出两者的区别）；结尾的点照样拒绝。
   - 把已有的不合规名字原样移动到别的目录也会被拒（“移动的目标名用新规则”的字面执行）。
   - `mkdir -p` 遇到不合规的一段时，前面已建的目录留着。
   - Agent 文件工具在所有后端都检查，没查 R7。
   - 没改的入口：Desktop `items.write` 新建桌面项（要先让客户端用 TS 版 `fix`）；`user_mgr::validate_username`（也用在登录上，收紧会锁住已有用户）；按路径被别处引用、只能“拒绝”不能“修正”的几处（skill 的 `references/`、许愿格 `host_program` 输出、`goal_jobs` 的 `put`、`opendan/rootfs` 同步、`app_loader` 挂载点、`rdb_mgr` 文件名、`lib_opendan` 的 `workspaces`/`transfer`）。
   - 上传文件夹时，名字带 `:` 的子项会被 cyfs-ndn `extract_object` 以 “unsafe directory entry” 拒掉，服务端修名字走不到；现在由 websdk 在建 DirObject 之前修好，旧客户端上传仍会失败。
7. **依赖**：三个服务库的 `Cargo.toml` 加了 `anyhow = { workspace = true }`（workspace 里已有，Cargo.lock 没有新 crate）；aiworkspace-store 把 `buckyos-api` 从 dev 依赖改成正式依赖；node_updater 直接依赖 `nfs_server`、`homestation`（多约 30 个已在 lock 里的 crate，拆成小库就要复制分享 token、可见性逻辑）、`jsonwebtoken`、`reqwest`（都是 workspace 依赖）。客户端加了 `tauri-plugin-dialog =2.7.0`（2.7.3 要求更新的 `@tauri-apps/api`）。

### 10.4 与正文不同的地方、替 owner 定的做法

1. **导出范围**按 T0-3 调整（`backup/scope.rs`）：`MACHINE` 加 `etc/product-profiles/`、`etc/container-runtime`、`etc/cyfs_gateway/`、`local/node_daemon/com.buckyos.runtime.plist`、`paios_images_state.json`；跳过 `local/app_native/`、执行器记录 `local/node_daemon/executor/`（属主必须是执行器的 euid，换机器就打不开）、`root_pkg_env/`、`node_daemon.lock`、`run.plist`、`desktop_status.json`、网关的 `config_cache` 与 `*_saved.json`、SQLite 的 `-shm`。顶层多一个 `var/`（fs_meta 的默认位置）。
2. **导入转换**比 §3.8 多三项（T0-2）：`system-config` 的 `executor.owner_agents`（10.3 第 3 条）；会话的 `binding.json`（换了地方就删，下次重新绑定，否则所有会话报 RuntimeMismatch）；Agent 工作区的 `location.directory` 和 Goal 的 `initial_skills[].ref`。一个 reader 只登记一个 `convert`，OpenDAN 的几项合成 `agents`。
3. **“服务在不在跑”只看本安装**：可执行文件在 `<root>` 下的进程（Linux 读 `/proc` 的 exe 和 argv0，macOS 用 `ps`，Windows 用 CIM）、挂载了 `<root>` 的容器。node_control 按进程名判断，同一台机器上的另一套安装会被误算。
4. **重置删得比导出范围宽**：数据区里的缓存和运行状态一起删（`scope::resettable`），日志、`tmp/`、`data/cache/` 非程序文件也删；只删本安装的应用容器和没有容器在用的 `buckyos-instance-*` 卷（WSL 容器运行时只给警告，没实现）；没有 `bin/node-daemon` 的目录（测试夹具）不碰容器。补回安装默认文件：有 `.buckyos_installer_defaults/` 用它，没有就用构建时嵌进 node_updater 的 `rootfs` 默认文件（`bucky_project.yaml` 的 `data_paths`）。
5. **R8 不拦**：导入时 Rust 能写长路径，数据在（N3）；`inspect` 在 Windows 上把超过 260 字符的路径列进警告。上限等 T0-11 实测再定。114 上旧布局的会话目录最长 323 字符；当前布局最长 223。
6. 备份目录名的时间是 UTC。`inspect` 对 `identity` 级备份返回成功、`restorable: false`。
7. 备份里 Windows 放不下的字符（`:`、`\`）在 Windows 上只由 `inspect` 报 `unportable_names`；路径拼接前另有 `scope::safe_here` 把关，不会拼出盘符前缀。
8. 导出失败时 `phase` 报失败的那一步（之后的重新启动不覆盖它）。
9. **修了 HEAD 里过期的 aicc reader**：`1bae4812a`（个人音色）把 AICC 存储升到 schema 8，reader 还认 7，任何用当前 AICC 跑过的 Zone 都会被 `migrate` 和导出拒绝。改为目标 8、7 视为 AICC 自己升级的版本、参考 DDL 加 `voice.sql`，`readers.toml` 同步。

### 10.5 测试

- node_updater：`cargo test -p node_updater -- --test-threads=1` 全过（单元 42，含新增 13；`installer_contract` 3；新增 `backup_contract` 1）。新增用例覆盖：范围、导出逐字节不变、链接 / 空目录 / 非 ASCII / WAL、改权限和时间后仍可读、取消和源数据被改都不留 `backup.json`、不合规名字（`--dry-run`、导出、`--no-validate`、Windows 规则含 R7）、`inspect` 的各种坏备份（缺清单、多份候选、文件损坏、owner 被改、索引被改、版本太新）、旧布局经 migrate 导入、导入失败回到空节点、中断后重做、非空节点、owner 证明（别的密钥、别的备份）、重置（身份备份逐字节相同、写不出身份备份时什么都不删、中断后重跑）、`status`、跨根目录和 Windows 路径写法的转换、`verify` 的通过 / 404 / JSON 不符 / 不可用条目。
- buckyos-api：`portable_name` 2、`node_control` 12 全过。
- 三个服务库：`cargo test -p {nfs_server,homestation,aiworkspace-store} --test backup_checklist` 全过（真起服务、离线出清单、再匿名逐条请求核对）。全量回归：nfs_server 全过；homestation 一个联系人用例偶发失败、单独重跑过；aiworkspace-store 的 `session.rs::a_registry_from_before_gets_the_speaking_columns` 失败，与本次无关。
- F 组：nfs_server 全过；control_panel 254 全过；msg_center 2 个 `test_group_remote` 失败（跨 Zone 入群，与改动无关）；agent_tool 3 个 grep 用例失败（本机没装 `rg`）。websdk `portable_name` / `ndm_client` 133 全过，Rust 与 TS 用 6 万个随机名字对比结果一致；Desktop `tsc` 干净，Files e2e 9/9；`buckyos-agent` `deno test` 170 过（在镜像目录跑；真实树要先由 `buckyos-build.py` 生成 `libexec/buckyos-tool`）。
- 客户端：`cargo test --lib` 167 过（在 Linux 构建容器里，本机缺 dbus）、vitest 222 过（含 `translations.test.ts`）、`tsc` 在链接本地 websdk 时干净。

### 10.6 真实 Zone DV（V1，PVE VM 301 alice，12-01）

环境：alice 原本跑 11-23 至 11-28 的混合构建，数据格式与当前 reader 不一致，先把 15 个宿主服务换成本树构建（旧文件留作 `*.bak-backup`）。为此还在 VM 上：给 task-manager 两个库补了两条索引（已有库不会自动加）；把 schema 3 的 HomeStation 库挪到 `data/homestation.bak-backup-schema3`（新 HomeStation 不读 3）；把没有版本标记的 kmsg 库挪到 `local/kmsg.bak-backup`（新 kmsg 起不来）；给 `security/start_config.json` 补了 `schema` 标记（激活早于这个标记）。这些都是“旧开发版数据 + 新版本”的问题，发布版本之间要靠 reader 和迁移代码处理，按 AGENTS.md 不做兼容。

步骤与结果：
1. 用 `share create` 建了文件、文件夹、带密码三个分享和一个已停止的分享，往 Public 放了一个文件。
2. `export --dry-run`：388 个文件、476 MB，没有不合规名字。`export --stop`：36 秒（含停服、重启），454 个文件、478 MB；验收清单 13 条（分享 4，其中 1 条已停止；Public 2；HomeStation 7）。
3. 导出后的原 Zone 上 `verify --via local`：12 条可用的全过，已停止的分享跳过。（第一版只等网关首页就开始请求，服务正在启动，误报 403/503，于是改成在期限内反复请求没通过的地址。）
4. `reset --stop`：31 秒；身份备份写到 `/root/buckyos_backup/BuckyOS-Identity-…`，节点变为 `empty`，日志清掉，安装默认文件补回、网关参数是未激活的；启动后 3182 激活页正常。
5. `inspect --root`：可恢复，无转换。`import --skip-owner-check --stop --start-after`：34 秒，`committed`，启动成功，节点 `activated`。
6. `verify --via local` 全过（12/12）；`--via public`（经 SN 解析）也全过；owner 用原口令登录成功，分享列表（含已停止的）和用户文件都在，15 个服务在跑。
7. 同一份备份导入到另一个目录 `/root/root2`：转换步骤正常，`committed`。

没跑：owner 证明的真实签名（CLI 用 `--skip-owner-check`；签名与验签由单测和客户端单测覆盖）。

### 10.7 没做、没验证的

- **V2（换宿主）没在真机上跑**：113 上找不到 Rust 工具链（114 没开机检查），本次没有构建 Windows、macOS 版 node_updater。能确定的只有：sled、SQLite、named store 的格式和文件名跨平台（T0-11）；114 的 macOS Zone 用 R1–R7 扫过没有不合规名字；Windows 路径写法的转换有单测。V2 要在有工具链的 Windows / macOS（或发布 CI 出的包）上补跑，同时把 T0-1（安装包装出来的属主与权限）和 T0-11 的 Windows 长路径一起测掉。
- V7（客户端 macOS / Windows 全流程）、K2 的 Windows 实测、V8（中途重启）、V11（版本类型互换）、V13 的界面部分都没在真实环境跑；V12 只有单测（改掉全部权限和时间、损坏一个文件），没用真实同步工具。
- D4 的 `[review]` 没更新（10.1）。
- WSL 容器运行时下重置不清实例卷。

### 10.8 12-01 第二轮（owner 答复后）

owner：“导入的时候如有需要，可以要求 owner 签名”（10.3 第 1 条选 c）；2–4 按我的意见。

- **换版本类型时重签设备文档**（`backup/device_doc.rs`）：`inspect --root` 发现备份的设备文档 `support_container` 与本机版本类型不符时，结果里给出 `device_doc`（要签的文档，只改 `support_container` 和 `iat`），转换列表里加一句说明；`import --device-doc <文件>` 用备份里的 owner 公钥验签、核对只改了这两项（否则 `owner_mismatch`），在转换步骤之后写入 `local/identity/<设备>/device_doc.jwt`、`did.json` 和 `security/start_config.json` 的 `device_doc_jwt`；node_daemon 每次启动把它登记进 system-config。带 `--owner-proof` 却没给需要的文档时返回新状态 `device_doc_required`（附 `device_doc`），`--skip-owner-check` 时只给警告。原来 `not_runnable` 里关于容器支持的两条提示去掉了。Zone 文档里嵌的设备文档不改：运行时没有地方从那里读 `support_container`。
- **客户端**：`ImportRequest` 带上 `device_doc`，同一次解锁签恢复证明和设备文档（`proof::write_with_device_doc`），以 `--device-doc` 传给 node_updater，用完删除。
- **修正**：`inspect` 的 `restorable` 原来在本机不是空节点时也为 false，客户端会因此拦下“已激活 → 三步向导”的路线；改为只表示“这份备份能不能恢复到这个节点上”，空不空看 `local.state`。
- 测试：node_updater 单测加一条（full 的备份 → Lite 节点：给出要签的文档、不给返回 `device_doc_required`、改了名字或用别的密钥签都被拒、正确签名后装好的文档是 owner 签的且 `support_container = false`）；客户端 Rust 测试加“与证明一起签、内容原样”，vitest 加 `deviceDoc` 透传。
- **修正（Windows 实测发现）**：导入最后一步在 Windows 上报 “拒绝访问 (os error 5)”：用只读句柄 `File::open().sync_all()` 刷盘，Windows 不允许；同时结果里 `recovery` 还写着 `unchanged`，其实数据已经写入。改为身份文件用 `write_atomic` 写，并把落定（身份、恢复记录、删导入记录）放进出错就回到空节点的那一段。`owner_agents` 被删时的警告只在 env、ops 非空时才说“自定义要重设”；R8 警告里的根目录不再带 `\\?\`。

**换宿主真实验收（V2，12-01）**：三台都装成 CI 这次提交（`e496060e0`，build261201）的程序文件：Windows VM 113（Win10，full，WSLC）、macOS VM 114（macOS 26.7.1 x86_64，Lite），以及 Linux VM 301（alice，DV 时已换成本树构建）。做法是从 CI 产物取各平台 payload，按 `.install-buckyos.json` 的模块清单覆盖程序文件，数据不动；node_updater 用本树在各自 VM 上原生编译（113：`C:\bk\env.ps1` + cargo；114：rustup），因为 CI 那份还没有本轮的改动。owner 证明和重签的设备文档都用 alice 真实的 owner 密钥签（开发测试密钥，助记词 `test … junk` 第 1 号，与 alice 的 owner 公钥核对一致），没有用 `--skip-owner-check`。

| 链路 | 结果 |
| --- | --- |
| Linux（alice，`/opt/buckyos`）→ Windows（`C:\BuckyOS`），full → full | `inspect` 列出根目录和宿主系统的转换、无本机放不下的名字；`reset --stop` 写出身份备份，计划任务被停用而不是删除（K2）；`import --owner-proof` 第一次在落定时失败（上面的 os error 5），重跑时先清回空节点再导入，成功（8 秒）；换上 CI 的 Windows 服务后启动，`verify --via local` 12/12 全过（停止的分享跳过）；alice 用原口令登录、分享列表（含已停止的）和文件都在 |
| Windows → macOS（`/Users/buckyos/BuckyOS Lite`，路径带空格），full → Lite | Windows 上 `export --stop --leave-stopped` 46 秒；macOS 上 `inspect` 给出要重签的设备文档（不跑容器）；只带证明时返回 `device_doc_required` 且没动本机；带上 `--device-doc` 后 4 秒导入成功，`did.json` 里 `support_container: false`；SSH 下直接启动 node_daemon（VM 没有图形登录，LaunchAgent 起不来），`verify --via local` 12/12；node_daemon 和 scheduler 的日志里是 `support_container: false`；登录、分享都在 |
| macOS → Windows（owner 的核心场景），Lite → full | macOS 上 `export --stop --leave-stopped` 36 秒；Windows 上重置、`inspect` 给出重签文档（跑容器），导入 6 秒成功，`owner_agents` 换宿主被删并给出警告；启动后 `verify --via local` 12/12，node_daemon 日志 `support_container: true`；登录、分享、文件都在 |
| Windows 长路径（R8） | 在 Windows 的 Zone 里放一个相对路径 300 多字符的文件：`export --stop` 照常复制（payload 里有它）、结束后自动重启且计划任务恢复为就绪；`inspect` 在 Windows 上列出 2 条超过 260 字符的路径；nfs-server 扫描这个目录没有报错。其它服务（Deno 工具、SQLite、容器挂载）读长路径没有测 |

仍没做的：客户端界面在 macOS / Windows 上的全流程（V7）；中途重启（V8）；Windows 上以客户端用户（而不是 SYSTEM）运行 node_updater；macOS 上经 LaunchAgent（图形登录）启动；T0-1 的安装包属主核对只看了这两台：113 的 `C:\BuckyOS` 继承 “Authenticated Users: Modify”，114 的根目录属于登录用户。

测试 VM 的状态变化：113 原来的 test.buckyos.io Zone（devtest，build261122）和 114 原来的 Lite Zone（test.buckyos.io，build261026）都被重置了，只留了身份备份（113：`C:\bk\dv\idbk\`，114：`~/dv/idbk/`）；两台都有 11-05 的 `clean-import` 快照可以回滚。现在 113 跑的是从 macOS 恢复来的 alice Zone（build261201），114 的 alice 数据在但已停止。

### 10.9 12-01 第三轮：V7 客户端全流程、V8 中途重启

两台测试 VM 都换成 test.buckyos.io（devtest）的 Zone，node_updater 用本树在 VM 上原生编译。客户端界面由 e2e 脚本驱动（Windows 走 WebView2 的 CDP，macOS 走测试构建里的脚本通道），身份用助记词 `test … junk` 第 0 号导入。系统的选文件夹对话框不打桩，从宿主机经 VM 控制台按键操作：Windows 输入路径、回车、Tab 到“选择文件夹”再空格；macOS 用 Cmd+Shift+G 输入路径再回车。V8 在 Windows 上以 SYSTEM、在 macOS 上以登录用户直接跑 node_updater（macOS 的重启是 `shutdown -r now`，之后在控制台登录，因为 Lite 随图形登录启动）；V7 全部由客户端以登录用户（不提权）运行 node_updater，这是 V2、V8 都没覆盖到的。

| 项目 | Windows 113（full） | macOS 114（Lite） |
| --- | --- | --- |
| V7 导出，不勾“保持停止” | 过：试算给出大小、剩余空间和预计用时，托盘显示维护中，结束后 BuckyOS 重新运行，记住了上次备份 | 过 |
| V7 导出，勾“保持停止” | 第一次不过（见下面第 2 条），修好后过：90 秒后 node_daemon 仍为 0，计划任务为停用 | 过：90 秒后仍停着 |
| V7 空节点上恢复 | 过：命令行 `reset` 后从客户端恢复，本机、外网验收都过 | 过：恢复的是 Windows 的 full 备份，客户端在同一次解锁里重签设备文档，装好后 `support_container: false` |
| V7 已激活节点走三步向导 | 过：跳过备份、重置（旧身份存到 `~/buckyos_backup`）、恢复、两次验收 | 过 |
| V7 操作中退出客户端再打开 | 过：6 GB 导出复制中走客户端自己的退出（`quit_confirmed`），node_updater 继续，备份完整（`inspect --deep` 可恢复），BuckyOS 重新运行 | 过：3 GB，同上 |
| V8 导出中重启 | 过：开机后 BuckyOS 由登录启动项拉起，目录里没有 `backup.json`，重新导出成功 | 过：6 GB 复制到 525 MB 时 `shutdown -r`，登录后 BuckyOS 随登录项起来（已激活、没有未完成的操作），半截目录里没有 `backup.json`；重新导出 32 秒完成，`inspect --deep` 可恢复 |
| V8 导出中手工启动 | 修好后过：返回 `source_changed`（原来是 `migration_failed`，见下面第 4 条） | 过：复制中 `launchctl bootstrap` + `kickstart`，返回 `source_changed`，没留下半截备份 |
| V8 导入中重启 | 过：BuckyOS 以未激活状态起来，客户端提示未完成，重新导入成功 | 过：复制到 3.2 GB 时重启，登录后 BuckyOS 以未激活状态起来（3182 在监听），状态 `pending=restore`；新开的客户端弹出“上次恢复没做完”，点“完成它”直接进恢复页；从客户端重新导入成功，本机、外网验收都过 |
| V8 重置中重启 | 过：再跑一次做完 | 过：进入 `delete` 时杀掉进程再重启，登录后状态 `residual`、`pending=reset`；再跑一次做完，节点为空，身份备份是第一次那份（完整） |

**这一轮发现并修好的（buckyos `ed8bdff5e`、`3af67efc8`，客户端 `8990664` 已由 owner 提交；其余未提交）：**

1. **Windows 上客户端拿不到 node_updater 的锁**（os error 5，停在 `lock`）：`.node-updater` 状态目录由提权的安装程序建，属主是 Administrators，DACL 里的 `OW` 于是只给了管理员组，不提权的客户端进不去。`windows_permissions::private_dir` 改为属主是当前令牌的用户，并显式给这个用户一条完全控制。已有的安装：owner 定（10.10-1）由提权运行的 node_updater 接管，见第 7 条。
2. **Windows 上停不住 BuckyOS**：安装程序以管理员身份注册保活计划任务 `BuckyOSNodeDaemonKeepAlive`，登录用户对它只有读权限；不提权的 `schtasks /Change /DISABLE` 返回“拒绝访问”，`node_control` 只记一条 warn 就往下走，保活任务一分钟内把 node_daemon 拉回来。影响“保持停止”、长导出（复制中途被拉起）、导入和重置，也影响托盘的“停止”。修法：
   - 安装程序（`pve-pack-system/installer/windows.ps1` 与 `package-kit/win_pkg/scripts/buckyos_postinstall.ps1` 的同一段 `SHARED NODE TASK`）注册后给这个用户加一条完全控制；`Register-ScheduledTask -Force` 覆盖注册会保留原有权限，所以只在没有这一条时才加。113 上实测：加了之后用户能停用、启用；用 `Set-ScheduledTask` 把运行级别改成“最高权限”被拒，`schtasks /RL HIGHEST` 停在要口令，不构成绕过 UAC。
   - `node_control::node_stop`（buckyos-api 和客户端的副本）：停用计划任务或 `systemctl stop` 失败时写进新字段 `autostart_left_on`；`node_updater` 的 `live::stop` 见到它就返回 `not_stopped`（结果里带 `autostart_left_on`），不再和保活任务赛跑。客户端为它单独给出文案“这台电脑上 BuckyOS 的自动启动关不掉……重新运行一次安装程序后再试”（9 种语言）。113 上用旧安装程序的权限实测：导出被拒、页面显示这句话、没有半截备份。
3. **恢复后的两项验收都显示“另一个备份或恢复正在进行”**（客户端，未提交）：导入完成后页面不等结果就去读状态（`void refreshStatus()`），紧接着的两次 `verify` 都撞上客户端“一次只跑一个 node_updater”。`session.runOperation` 改为先等本页正在进行的状态读取结束；新增 `session.test.ts`（去掉这行会失败）。命令行重跑 `verify` 本机、外网都是成功，说明恢复本身没问题。
4. 导出中服务被启动时报 `migration_failed`（被锁的 sled 文件 os error 33，停在 `scan`）：复制出错且发现服务在跑时返回 `source_changed`，其它 I/O 错误返回 `io_failed`；导出、导入的复制阶段补上 `copy` 进度。
5. Windows 原生跑 node_updater 单测：两条用例的数据是 Unix 才成立的（测试自己开着 SQLite 不关，Windows 删不掉；名字里带 `:` 在 Windows 上建不出来），已改；Windows 原生 41 + 1 + 3 全过，Linux 也过。
6. 客户端加了测试用的 `data-testid`（重置完成后的“下一步”、验收的问题和失败提示），未提交。
7. **已有 Windows 安装的 `.node-updater`**（10.10-1，未提交）：`Store::open` 碰到已存在的状态目录时调 `windows_permissions::adopt_private_dir`：属主不是当前令牌的用户就把属主和 DACL 换成 `private_dir` 现在的规则（`SetNamedSecurityInfoW` 同时把新的可继承项推给目录里已有的文件）；SYSTEM 不接管（不是桌面用户）；不提权时拿不到权限，`PermissionDenied` 照旧由后面的检查拒绝。安装、升级时安装程序以提权的登录用户跑 `migrate`，会经过这里。新单测 `adopts_a_state_directory_an_elevated_installer_left_to_administrators`（Windows 原生 42 + 1 + 3 全过）。113 实测：把目录换回旧安装程序的样子（`O:BA`，只有 SY/BA/OW）后，不提权的 `export --dry-run` 停在 `lock`（os error 5）；以提权的登录用户跑一次后目录属主变成登录用户、`lock` 文件继承到这个用户的权限，不提权再跑成功。
8. **验收里被跳过的地址**（10.10-2，客户端，未提交）：每类显示 `通过 / 检查了的`（不再把跳过的算进分母），有跳过时卡片下另起一行“跳过 N 个备份时就已失效的地址，比如过期或撤销的分享。”（`node_backup.verify.skipped`，9 种语言）；`view.test.ts` 加了用例。114 上从客户端恢复后显示“Shared links 3 / 3”和这一行。

**观察到、没改的：**
- 导入后 BuckyOS 启动期间托盘短暂显示“出错”：托盘把启动中（Yellow）有意显示成警告，下一次刷新就好，不是备份恢复的问题。
- 操作中退出再打开：两台上导出都在重新打开前就结束了，没观察到“另一个程序正在处理”的提示和托盘在这期间的样子；重新打开的客户端不知道这次备份（“上次备份：还没有”），因为记录它的是发起导出的那个客户端。
- Windows：停服后重启电脑，计划任务保持停用，直到下一次启动 BuckyOS；登录启动项照常在登录时拉起（与 macOS 登录项一致，K2 的既定行为）。
- 本地编译的 node_updater 没有版本环境变量，报的 build 是 `0+build261201`，只影响测试显示。

**测试 VM 现状**：113 的 test.buckyos.io 已从 Windows 备份恢复、BuckyOS 已停（计划任务停用），`.node-updater` 是经第 7 条接管后的样子；114 的 test.buckyos.io 是 V8 导入中重启后从客户端重新导入的、正在运行（同一身份只在 114 上跑）。113 的保活任务已是新安装程序给的权限。测试用的大文件已删。

### 10.10 要 owner 定的事（第三轮）

1. ~~已有 Windows 安装的 `.node-updater` 属主~~：owner 定 a（提权运行的 node_updater 改成登录用户），已实施，见 10.9 第 7 条。
2. ~~“分享链接 3 / 4”的显示~~：owner 定改，已实施，见 10.9 第 8 条。
3. **安装程序的改动在 pve-pack-system 和它的 package-kit 子模块（buckyos-pack-installer）里**，两处必须一致；package-kit 要先提交，再在 pve-pack-system 更新子模块。
