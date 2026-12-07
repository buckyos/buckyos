# 公开发布基线：清理旧格式兼容代码 + Node Updater 基线初始化 TODO

日期：2026-12-06。状态：**owner 已答复 §9（Q1–Q10），12-06 按答复实施中，未提交**。实施记录见 §12。写给接手实施的 CodeAgent。

owner 的要求（原话）：

> 这个版本即将成为公共发布的版本，并成为 node-update 的基线版本。
> Review 系统里存在的、兼容“旧数据格式的”处理代码，这些代码理论上应该改成报错，并在日志中输出“卸载旧版本，升级到正式发布版”。这也包括 node-update 里可能存在的“版本升级逻辑”。
> 完成 node-update 的相关文档的基线初始化工作，为发布后的下一个版本按流程的 Review 提供准备。

涉及仓库与源码核对基线（都在 main，工作区干净）：

| 仓库 | 提交 | 本 TODO 涉及的部分 |
| --- | --- | --- |
| buckyos | `b38b9aba7` | 各服务、`node_updater`、Desktop、文档与流程 |
| buckyos-pack-installer（`src/publish` 子模块） | `8b8ee5a` | 离线安装包的安装钩子 |
| pve-pack-system | `79f4174` | 在线安装、卸载脚本 |
| BuckyOSApp | `d827a38` | 客户端本地数据、备份恢复界面的文案 |
| buckyos-websdk | `80e69ba` | SDK 与 `buckyos` CLI |
| cyfs-ndn | `a4fb768` | named_store、fs_meta、package-lib |
| cyfs-gateway | `d05b7af6` | 网关落盘数据 |
| buckyos-base | `11a1f26` | name-lib、name-client |
| buckyos-devkit | `3fb282d` | 两处死代码 |

行号都是这些提交上的行号。§3–§5 的清单来自分模块读源码；标 ✔ 的条目本文作者又逐行核对过，其余条目动手前先读一遍代码确认，和这里写的不一致时以代码为准，并把差异记到文末的实施记录里。

用词：

- **基线版本**：第一个公开发布的版本。版本号、构建号、tag 由 owner 定（Q1）。
- **开发期格式**：只在基线之前的构建里出现过的落盘格式和安装布局。按 [Node Updater 设计](../product/buckyos_desktop_installer/Node%20Updater%20设计.md) §5，它们不计入历史兼容范围。
- **落盘数据**：SQLite 库、sled、`$BUCKYOS_ROOT`（下文写作 `<root>`）下的文件、system-config 的值、桶里的应用数据、客户端本地文件。
- **协议格式**：会被别的系统读到的格式（DID 文档、标准对象、跨 Zone 消息、kRPC 参数）。不在这次“改成报错”的范围，见 §6。
- **提示句**：owner 要求的那句“卸载旧版本，升级到正式发布版”，具体文字见 §1.2。

## 0. 结论先行

1. **规则只有一条：读到开发期格式就报错，不升级、不改写、不当作没有、不回退到默认值；报错里带提示句。** 基线之后的格式变化只走 `node_updater`，服务打开数据时不再自行升级（§1）。
2. **系统大部分已经是严格的。** 11-19 引入 `node_updater` 时，内核各库已经改成“空库才建，版本不等就报错”。剩下的兼容代码分三类：十几处静默升级或改写（§1.1 的 A 类），几十处容忍读取（B 类），几处“读不懂就当作没有”（C 类）。
3. **C 类最危险，先改。** 最典型的一处：`etc/node_identity.json` 的 schema 不符时，node_daemon 把它当作“文件不存在”进入激活模式，重新激活会覆盖旧身份（K1）。
4. **`node_updater` 自己有三处升级逻辑要去掉**：把 `etc/start_config.json` 搬进安全目录（U1）、对 AICC schema 3–9 放行（U2）、照搬 cyfs-ndn 的配置字段别名（U3）。
5. **现在有一处登记和代码不一致，当前版本自己的数据会被 `node_updater` 拒绝。** AIWorkspace 的 `library.sqlite` 12-02 起建成版本 2（本机 Zone 的库也是 2），`node_updater` 和 `readers.toml` 仍按 1 校验（U4）。按代码读，现在的 Zone 做覆盖安装或导出备份会得到 `unsupported_schema`；没有实跑。基线验收必须包含“当前版本建出来的 Zone 能通过当前版本的 `migrate` 和 `export`”（V2）。
6. **“卸载旧版本”这条路现在走不通。** 各平台的卸载默认保留数据和身份，重装时仍被判成“已有安装”，旧数据照样被拒。提示句要么写明删哪个目录，要么卸载器给出连身份一起删的选项（I5，Q3）。
7. **安装器现在不区分 `unsupported_schema` 和 `migration_failed`**，失败文案是“Reinstall the same build to resume”，对开发期数据是误导（I1–I3）。
8. **`readers.toml` 的 `[review]` 停在 11-23（`fb5eaf9af`），之后 180 个提交没有复核过**，其间新增的落盘数据大多没登记（§5）。基线初始化 = 补登记 + 复核到发布提交 + 写第一份发布记录 + 留一份基线数据样本 + 改流程文档里“仍在开发阶段、不做兼容”的说法（§7）。

## 1. 规则

### 1.1 什么要改成报错

读落盘数据时，为开发期格式留的路都要去掉：

| 类 | 现在的做法 | 改成 |
| --- | --- | --- |
| A 静默升级、改写 | 按版本号逐级升级；`ALTER TABLE … ADD COLUMN`；读到旧文件就写成新格式；把旧位置的文件搬到新位置 | 版本或布局不是基线的就报错。升级代码删除 |
| B 容忍读取 | 没有版本标记也接受；旧字段名的 `serde(alias)`；为旧数据加的 `default`；保留的旧枚举值；写了 schema 标记但读的时候不检查 | 只认基线格式。写了标记的，读的时候必须检查 |
| C 当作没有 | 解析失败 `.ok()` 后按“不存在”处理、用默认值继续、随后覆盖写 | “文件或 key 不存在”和“存在但读不懂”分开：前者照旧，后者报错 |

三种情况不改成报错：

- **协议格式**（§6）：列出来由 owner 逐条定，默认不动。
- **可重建的缓存和界面状态**：不符就丢弃重建，不保留读旧值的代码，也不报错。前提是它不在备份范围里（`src/kernel/node_updater/src/backup/scope.rs`），也没登记在 `readers.toml`。
- **卸载侧对旧安装的识别和清理**：保留。“卸载旧版本”靠的就是它们（清单见 §4.5）。

动每一处之前先确认一件事：**当前版本全新安装产生的数据会不会走到这段代码**。有三处“补结构”同时是新库的建库路径（AIWorkspace 的 F7，msg-center 和 repo-service 的 F11），直接删会让新库缺表，要先把 DDL 挪进建库语句。清单里每条都标了“新装会走到”或“新装不走”。

### 1.2 提示句

buckyos 仓库内只定义一次，放 `src/kernel/buckyos-api`（常量加一个拼接函数，带上数据区、实际标记、期望标记）。文字先按下面的写，owner 可以改（Q4）：

- 日志和 `node_updater` 结果（英文，与现有日志一致）：`This data was written by a pre-release build of BuckyOS and cannot be upgraded. Uninstall the old version, then install the official release.`
- 安装器和客户端界面（按界面语言）：`这些数据由正式发布前的版本写入，不能升级。请卸载旧版本，再安装正式发布版。`

三个依赖仓库（cyfs-ndn、cyfs-gateway、buckyos-base）不依赖 buckyos-api，也会被别的产品单独使用：它们只需返回明确的“格式不受支持”错误（哪份数据、实际值、期望值），不带 BuckyOS 的提示句。用户看到提示句的地方是 `node_updater` 的结果和安装器。

### 1.3 基线之后的规则（写进流程文档，P 组）

- 落盘格式变化必须同时：改版本标记；更新 `readers.toml`；在该模块的 reader 里提供从上一个发布格式到新格式的转换，由 `node_updater` 在停服时调用；用基线数据样本补测试。
- 服务打开数据时不做升级。设计 §3 允许的三种情况不变：schema 相同就跳过；需要转换时由 `node_updater` 转换；模块声明自己能读的记录级格式可以保留（比如不同客户端版本写的消息对象）。
- 同一个版本号下不许改结构。开发期有过三个例子：msg-center 在版本 13 下加表（F11）、会话文件在 `session_state/6` 下加字段（§3.6）、AICC 的在途记录（F4）。

## 2. 现状

### 2.1 node_updater

- 设计与实现计划：[Node Updater 设计](../product/buckyos_desktop_installer/Node%20Updater%20设计.md)、[Node Updater 实现计划](../product/buckyos_desktop_installer/Node%20Updater%20实现计划.md)。登记表 [readers.toml](../src/kernel/node_updater/readers.toml)，32 个 reader。
- reader 现在只做校验，没有任何格式转换；唯一产生 `Change` 的是 `files::startup` 的位置迁移（U1）。准备、暂存、统一 apply、中断恢复这套机制由 `transaction.rs` 的单测覆盖。
- 结果只有 `success` / `unsupported_schema` / `migration_failed`。`Failure` 只有 `unsupported: bool`，不区分“太旧”和“太新”（设计 §6 要求返回原因）。
- `--identity` 输出 `target_build`、平台、SDK 下限、各 reader 的 schema、依赖仓库的提交、`[review]`，CI 写进 `bin/node-updater/release.json`（`.github/scripts/write-install-descriptor.py:58-76`）。
- `[review]`：`commit = fb5eaf9af…`、`date = 2026-11-23`。之后 `readers.toml` 改过 10 次（加了 config-feed reader、AICC 升到 10、HomeStation 升到 4 等），`[review]` 没更新。`python3 .github/scripts/audit-node-readers.py` 现在报告：buckyos 180 个提交、buckyos-base 2 个、cyfs-gateway 8 个、cyfs-ndn 7 个；三个依赖仓库里登记的 13 个源文件没有提交。
- 没有“BuckyOS 发布版本 → 各模块 schema”的发布记录（设计 §5、实现计划 §5 第 5 项都要求有）。

### 2.2 安装与卸载

- 所有平台的覆盖安装都先跑 `node_updater preflight`、`migrate`，成功后覆盖程序，再 `record-install`。安装钩子里已经没有搬 `start_config.json` 的代码（buckyos-pack-installer `b0f19fd`，11-19 移除）。
- 安装器对 `migrate` 的失败只看 `recovery`，不看 `status`。文案：NSIS “Node update failed. See the installation log. Reinstall the same build to resume.”（`src/publish/win_pkg/installer.nsi.in:397,400` ✔）；其余是 “Node migration failed”。
- 卸载默认保留数据：

| 入口 | 删什么 | 留什么 |
| --- | --- | --- |
| DEB | 只删包内文件（没有 prerm / postrm） | 数据区、`security/`、运行期生成的 `etc/`、systemd unit |
| RPM | 同上，另外停服务 | 同上 |
| macOS 离线 pkg | 没有卸载脚本，只能用在线 `uninstall.sh` | — |
| Windows NSIS | 程序和 `clean_paths`（`data/var`、`data/cache`、`local`、`security`、`logs`、`etc`）；询问后选“是”删整个目录 | 选“否”时留 `data/home`、`data/srv`、`storage`（身份此时已经删了，和问话不一致） |
| 在线 `uninstall.sh`（Linux、macOS） | 默认只删程序和启动项；`--delete-data` 删数据、缓存、日志 | `--delete-data` 也保留 `security/`、`local/identity`、`etc/` 下的身份文件（含旧位置的 `start_config.json`）。没有删身份的选项（`pve-pack-system:installer/uninstall.sh:27,89-101` ✔） |
| 在线 `uninstall.ps1` | 同上，交互询问是否删数据 | 身份 |
| 开发 `uninstall.py` | 默认删模块和 `clean_paths`；`--all` 删整个 `<root>` | 默认留 `data/home`、`data/srv`、`storage` |
| 开发 `start.py --all` | `clean_paths` | 已有的 `data/`、`storage/`；加 `--wipe-data` 才删 |

- 重装时“已有安装”的判定（在线：`linux.sh:219-224`、`windows.ps1:1882-1883`；离线：根目录非空）覆盖了上面所有残留。只有 NSIS 选“是”、`uninstall.py --all`、手工删目录三种情况，重装后不会再进 `node_updater`。

### 2.3 已经是严格做法的地方（改法照它们写）

- `buckyos_sqlite_schema::initialize`（`src/kernel/sqlite_schema/src/lib.rs` ✔）：空库才建，否则 `user_version` 必须相等。nfs filedb / copy、AIWS users / sessions / library、verify-hub、workflow 都走它。
- task-manager（`task_store.rs:153-322`）、dispatcher（`dispatch_db.rs:102-160`）、system-config sled（`sled_provider.rs:22-82`）、kmsg（`sled_msg_queue.rs:144-190`）、node_executor（`store.rs`）、host_account（`host_account.rs:65-75`）、HomeStation 开库（`db.rs:84-92`）、AICC settings、OpenDAN 会话的 load / binding / run.json、control_panel 的安装事务、websdk 的 CLI 配置和 PIKG 读取。
- 这些地方只缺提示句（G2）。

## 3. 清单：buckyos 仓库

每条：位置 — 旧格式是什么 → 现在怎么处理；新装是否走到；怎么改。路径省略了 `src/` 前缀的会写全。

### 3.1 node_updater（U 组）

- **U1 ✔** `src/kernel/node_updater/src/readers/files.rs:62-114`，登记在 `readers.toml:219-225` — 旧位置 `etc/start_config.json` → 搬到 `<security>/start_config.json`，两处都有且内容不同时确认后归档成 `start_config.legacy.json`。新装不走（激活直接写安全目录：`node_daemon/src/active_server.rs:2201`、`make_config.ts:818`、`active.ts:311`）。改：旧位置有文件就返回 `unsupported_schema`；`areas` 去掉 `security/start_config.legacy.json`；`etc/start_config.json` 仍留在 `areas` 里，这样旧位置的文件仍归这个 reader 管。
  - 连带的测试：`tests/installer_contract.rs:43-105`、`src/backup/tests.rs:445-453`、`.github/scripts/verify-staged-updater.py:20-24,55-61`（CI 用这次搬迁当“有改动的成功路径”，去掉后改成：当前格式的节点 `migrate` 成功且 `changed_areas = 0`；旧位置的文件得到 `unsupported_schema`）、`src/publish/tests/test_node_update.py:92`。
  - 安装器“已有安装”判定里的 `etc/start_config.json` 保留，否则旧目录会被当成全新安装直接覆盖。
- **U2 ✔** `src/kernel/node_updater/src/readers/sql.rs:419-459` — `AICC_SELF_UPGRADED_SCHEMAS = [3..9]`：AICC 库的标记是 3–9 时跳过校验，留给服务自己升级。改：删常量和放行，只认 10。和 F1 一起做。测试 `src/readers/tests.rs:69-106`（`aicc_accepts_older_policy_databases_…`）改成验证 3–9 被拒绝。
- **U3 ✔** `src/kernel/node_updater/src/readers/sql.rs:549,564,578`、`src/backup/export.rs:88`、`src/backup/convert.rs:144` — 读 `storage/named_store.json`、`etc/fs_daemon.json` 时照搬了 cyfs-ndn 的字段别名（`targets`、`base_dir` / `root_path` / `store_path`、`meta_db_path` / `fs_meta_path`）。没有任何写入方用过这些名字。改：和 D1 一起删。
- **U4 ✔ 登记与代码不一致，优先修** `src/kernel/node_updater/src/readers/sql.rs:788-794`、`readers.toml:295` — `library.sqlite` 按版本 1 校验，代码建的是 2（`src/frame/aiworkspace/store/src/library.rs:308`）。`Library::open` 在 AIWS 服务启动时执行（`server/src/lib.rs:170`），所以每个 Zone 都有这个库。改：目标改成 2，`readers.toml` 的 `schema` 改成 `… library 2 …`；`readers/tests.rs` 没有覆盖 library，补一条。
- **U5** `src/kernel/node_updater/src/readers/sql.rs:746-767,823-843`（`check_workspace_layout`）— 把 `table_records_created` 索引、`registered_entries` 表当作“可有可无”。它们其实是每个工作区打开时都会建的（F7）。改：F7 把它们并入建库 DDL 后，这里改成必备。`session_events`（公开课克隆时才建）继续可选。
- **U6** `src/kernel/node_updater/src/backup/inspect.rs:141-170`（`modules`）— 备份里某个 reader 的 schema 和本机不同、且备份不比本机新时，标成 `convert`（“迁移会处理”）。现在没有任何转换。改：没有登记转换的不同一律 `unsupported`，原因分“备份比本机新”和“开发期格式”（带提示句）。等第一个真正的转换出现再恢复 `convert`。BuckyOSApp 的界面文案见 I4。
- **U7** 结果里区分太旧和太新（设计 §6）。`Report` 加一个机器可读的字段（建议 `advice`：`uninstall_pre_release` / `upgrade_buckyos_first`），`reason` 末尾拼提示句。判定：`unsupported` 且数据不比目标新（用已有的 `source_build` 和 `backup/inspect.rs` 的 `build_number` 比较，读不到 `source_build` 也算）→ `uninstall_pre_release`。安装器和客户端按这个字段显示（I1–I4）。
- **U8** 整体下限（Q2，owner 同意才做）：`system/buckyos_info` 记录的构建早于基线构建时，在读任何 reader 之前就返回 `unsupported_schema` + `uninstall_pre_release`。
- **U9** 运行时和 `node_updater` 对同一份数据判断不一致的三处，统一成 `node_updater` 的严格做法：K2（zone_lkgs）、K5（工具回执）、K9（install_record）。

### 3.2 内核（K 组，`src/kernel/`）

- **K1 ✔ C 类，最先改** `node_daemon/src/node_daemon.rs:1989-2012` — `etc/node_identity.json` 读不出来（包括 schema 不是 `buckyos.node_identity.v2`，`buckyos-api/src/device_identity.rs:76-88`）→ 和“文件不存在”走同一分支，带 `--enable_active` 时进入激活模式。所有打包安装都带这个参数。新装走“不存在”那一半。改：只有文件不存在才进激活；存在但读不出就报错退出。
- **K2** `node_daemon/src/zone_boot_resolve.rs:242-262` — `etc/*.zone_lkgs.json` 解析失败或 schema 不符 → 警告后当作首次启动，重新解析后覆盖。新装不走。`node_updater` 对同一文件是拒绝的。改成报错（Q9 可改判为缓存）。
- **K3** `node_daemon/src/app_loader.rs:4703-4728` — 旧位置的 `etc/start_config.json`、`etc/ca_key.pem`、含私钥的 `etc/scheduler/boot.template.toml` → 已经是报错。只换文案。
- **K4** `buckyos-api/src/ext_tools.rs:478-480,636-638,767-779` — `system/ext_tools/desired/<id>`、发布目录条目里没有 `app_id`（12-02 之前写的）→ 取空串，并且“任一侧为空就算同一发布者”。新装不走；线上目录是否都带 `app_id` 要先查。改成报错，`same_app` 去掉空串放行。测试 `ext_tools.rs:1258`（`a_desired_record_from_before_app_ids_still_reads`）翻转。
- **K5** `buckyos-api/src/ext_tools_install.rs:494-511` — `tools/installs/*.json` 解析失败被忽略，也不检查 `schema` → 旧回执被当作“未安装”。新装不走。改成报错。`:182` seed 包没有 `app_id` 时的回退：先查当前 seed 清单是否都带，都带就删。
- **K6** `buckyos-api/src/rdb_mgr.rs:75-76,81-82` — `rdb_instances` 里没有 `version`、`partitions`（08-30 之前的写法）→ 取 1、`[user_data]`。内置服务不走；第三方 AppDoc 可能走。改：系统服务的 spec 改成必填；AppDoc 一侧算外部输入，保留（Q8）。测试 `rdb_mgr.rs:830,851` 相应调整。
- **K7** `buckyos-api/src/control_panel.rs:711-721`（`user_did_from_doc_value`）— `users/<id>/doc` 的 DID 字段认 `id` 或 `did`。现在只写 `id`。改成只认 `id`。调用方：`verify_hub/src/directory.rs:123`、`node_daemon/src/app_loader.rs:2342`、`sys_config_service/src/main.rs:395`。`sys_config_service/src/main.rs:302-318`（profile 的 `did` / `id`）与 D7 一起定。
- **K8** `buckyos-api/src/node_control.rs:1617-1647`（macOS）— root 身份的旧 node_daemon 留下的 `local/node_daemon/executor` → 改名成 `executor.legacy-root-<时间>` 搁置。新装不走。改成报错，和 I6 一起。BuckyOSApp 里有这份文件的拷贝（`src-tauri/src/node_control.rs`），要同步。
- **K9** `scheduler/src/install_plan_executor.rs:731,741` ✔ — 已有的 `users/*/apps/*/install_record` 解析失败 → `.ok()` 当作不存在，随后覆盖写。新装不走。改成报错。`:348` 读 InstallRecord 不检查 `schema_version`，补上（同文件 `:120`、`:304`、`:1058`、`:1163` 是严格的，照它们写）。
- **K10** `scheduler/src/scheduler.rs:1129-1144` — 旧调度器把 local-models 放了两处 → 取 node id 最小的并警告。新装不走。改成报错。
- **K11** `node_daemon/src/model_runtime/mod.rs:247-281`、`process.rs:29-30` — 本地模型状态文件里 12-04 后加的字段缺失取默认。归入 §3.6 的“同号内后加字段”。
- **K12** `buckyos-api/src/aicc_client.rs:4421-4426` — `enabled_inventory_models = None` 表示发布全部，注释写“backward compatible”。这是现行语义，新装会走。**不能删**，只改注释。
- 没有发现兼容代码的模块：task_manager（含 dispatcher）、verify_hub、workflow 的持久化、kmsg、kevent、klog、klog_daemon、slog、slog_daemon、config_feed、sqlite_schema、node_executor。

### 3.3 frame 服务（F 组，`src/frame/`）

AICC：

- **F1 ✔** `aicc/src/storage/mod.rs:429` 与 `:446-561`、`storage/policy.rs:28-38` — RDB `aicc-usage-log` 的 3–9 → 10 升级链（`upgrade`、`upgrade_from_v3`、`upgrade_policy_catalog`、`V3_TABLES`）。新装不走：空库直接执行三份 .sql 并写标记 10（`:400-416`）。改：删 `:429` 这一臂，3–9 自然落到 `:430-434` 的 `UnsupportedSchema`；整条链和只服务升级测试的 `:115-131` 一起删。测试 `storage/tests.rs:72,1799,1855,1901,2080`、`storage/policy/tests.rs:281` 翻转；`storage/tests.rs:50` 现在只测 2 和 11，加上 3–9。
- **F2** `aicc/src/provider/inventory.rs:749-752` — LKGS 快照里 10-28 为旧快照加的两个 `default`。快照的 `schema_version` 3 已严格校验。去掉 default。
- **F3** `aicc/src/storage/mod.rs:1325-1388`、`execution/mod.rs:2473-2489` — 本版读不出的在途任务记录 → 改写成 failed。改成报错会让一条读不出的记录挡住 AICC 启动（Q10，先不动）。测试 `storage/tests.rs:1144`。
- **F4** `aicc/src/execution/mod.rs:859` 等 — `record_json` 里后加字段的 default。记录只在任务在途和幂等窗口内存在，先不动。
- **F5** 带 `group_id` 的 API Token（`service/api_tokens.rs:313-320` 等，注释称 legacy，但 `api_token.create` 仍能新建）、旧编辑接口 `policy.upsert/list/get/delete`（Desktop 的 `aicc_policy.ts:116` 还在调）。是 RPC 和现行功能，见 §6。

AIWorkspace：

- **F6 ✔** `aiworkspace/store/src/library.rs:328-336,346-348` — `library.sqlite` 版本 1 → `FROM_V1` 静默升到 2（12-02 加）。新装不走。改：删 `FROM_V1` 和 `open` 里的分支，版本 1 由 `initialize` 拒绝。和 U4 一起。
- **F7 ✔ 新装会走到** `aiworkspace/store/src/workspace.rs:629,631` — 每次打开工作区都执行 `RECORD_ORDER_INDEX`（`schema.rs:11`）和 `REGISTERED_ENTRIES_DDL`（`entries.rs:290-299`），给 11-20、11-21 之前的库补索引和表；新库也靠 `create()` 末尾调 `open()` 才建。改：并入 `DOC_DDL`、`LOCAL_DDL`，从 `open()` 删掉。`DOC_DDL` 也用于离线副本（`store/src/export.rs:455`），一起核对。之后做 U5。
- **F8** `aiworkspace/server/src/main.rs:132-139` — system-config 没有 `services/aiworkspace/settings` 或解析失败 → 用默认值继续。scheduler 在 boot 时写入这个 key。改：缺 key 报错；解析失败报错。
- **F9** `aiworkspace/store/src/service.rs:152,182,419,439` — 打不开的工作区在列表里静默跳过；`:126-141` 在判版本之前就写每个 `local.sqlite` 的 `runs` 表。改：打不开要有错误日志（带提示句）；判版本之前不写库。
- **F10** `aiworkspace/store/src/export.rs:694-695` — 导入时给没有 name 的实体补名。新装会走（个人实体导出时不带 name）。**保留**，只改两处过时的注释（“Storage 5 → 6”、“a package of an older build”）。
- 需 owner 定的（Q7）：同名工作区的容忍和 `ws.select_name`（`store/src/service.rs:315-370`）；没有 `commit_deltas` 的旧 Commit（`workspace.rs:1827-1831,1927-1933`）；`manifest_version` 1–6（`core/src/types.rs:1851-1857`）；HTML 控件 host API 2–7、缺 `api_version` 当作 2（`core/src/types.rs:181-188,2239-2256`）；宏的 `program.api_version` 不是 3 仍可保存（`core/src/wish.rs:158-168`）；Commit 请求的 `protocol_version` 1.0 / 1.1（`core/src/model.rs:60-73`）。

msg_center、repo_service、HomeStation、control_panel、local_models：

- **F11 ✔ 新装会走到** `msg_center/src/msg_box_db.rs:173-196`、`repo_service/src/repo_db.rs:128-145` — `initialize_pool(pool, 版本, &[], &scripts)`：建库用的 DDL 放在“每次打开都执行”的参数里。结果是版本号不变也能给旧库补表（实例：11-25 往 `groups.sql` 加了 `group_received_invitations`，msg-center 仍是 13）。改：DDL 移到 `create` 参数，`on_open` 置空。测试 `msg_center/src/msg_box_db_tests.rs:122`（`stale_service_schema_adds_friend_requests_…`）翻转。service spec 里存的 override DDL 怎么处理要读代码后定；Postgres 分支没有版本标记，桌面版不走，本次不动。
- **F12** `msg_center/src/group_types.rs:726-734` — `MessageMeta.standard_text` 缺失当 true（11-21 加，注释写明是为旧数据）。改成必填，删 `:1016-1017` 为它留的检查。
- **F13** `msg_center/src/group_store.rs:43-96`、`group_sync.rs:262`、`group_remote.rs:15,40` — `GroupState` 等四种记录的 `schema_version: 1` 只写不查。补检查。
- **F14** `msg_center/src/main.rs:588-593` 与 `control_panel/src/agent_mgr.rs:1266-1273,3245` — profile 里 Telegram 账号的旧 `user:` 前缀 → 剥掉。写入口现在存裸 id。改：两处一起删，带前缀的报错。测试 `msg_center/src/main.rs:1716`、`control_panel/src/agent_mgr.rs:4779`。
- **F15** `homestation/src/publish.rs:110-120`（`get_entry_at_path`）— `published` 表里以 `cyfs://` 开头的旧条目 → 按 `https://` 查不到就查 `cyfs://`（10-31 为 demo 上已部署的开发期数据加的）。新装不走。改：删回退，调用方（`api.rs:592`、`stream.rs:402`、`pull.rs:306`）改回 `get_entry`。测试 `homestation/tests/legacy_entries.rs:19,63`。`protocol.rs:305` 把 `cyfs://` 当作 `https://` 的等价写法，写在已签名的对象里，别的 Zone 也可能有，见 §6。demo.buckyos.io 上有这批旧数据，发布前要重置（V5）。
- **F16** `homestation/src/settings.rs:126-131` — `user_settings` 解析失败 → 静默回到默认值，下次保存覆盖。改成报错。
- **F17 ✔** `local_models/src/service.rs:324-339`（`ensure_settings`）— `services/local-models/settings` 的 schema 不符 → 只改写标记后保存。同函数首次生成 `api_key` 的分支新装会走，不能删。改：schema 分支报错。
- **F18** `control_panel/src/download_mgr.rs:276-296` — task-manager 没有注册 `download/v1` 的通知版 schema 时自己注册后重试（服务间版本错位）。低优先，先不动。

OpenDAN 系（协议层本来就是“旧版本拒绝”，`lib_opendan/src/protocol/mod.rs:4-7`）：

- **F19** `lib_opendan/src/state/registry.rs:796-803`、`session/mod.rs:84-94`、`session/live.rs:34-45` — 旧 schema 的会话只读可看：post 报 `SessionReadonly`（文案叫用户 migrate，仓库里没有 migrate），但 `SessionDir::config()/state()/summary_opt()` 不查 schema，列表和历史照常读。改成读的时候就报错。测试 `tests/input_tasks.rs:582-601`。
- **F20** `lib_opendan/src/skills.rs:50-81,99-168` — `.meta/skills.json`、`.meta/skills_state.json` 的 `schema` 缺失或旧值都接受，下次保存静默写成当前值。新装走这两个函数的“文件不存在”分支。改：文件存在且 schema 不是当前值就拒绝（`node_updater` 的 `readers/files.rs:266-281` 已经这样查）。
- **F21** schema 写了不查：`lib_opendan/src/state/goals.rs:493-496,716-733,1306-1343`（goal.json、state.json、epochs、activations.jsonl、schedule.json）、`goal_jobs.rs:298-301,324`、`session/mod.rs:92-94`（summary.json）。补检查。
- **F22** `lib_opendan/src/state/runtimes.rs:444-452`（`ensure_builtin`）— 内置 runtime 记录版本不是 5 或读不出 → 警告后整条重写。“文件不存在”分支是正常建记录，不能删。改：读不出或版本不符报错。同类只警告跳过的：`runtimes.rs:107-111`、`state/workspaces.rs:447-452`。
- **F23** `lib_opendan/src/host/maintenance.rs:44,134-186`（`FORMER`）— 旧内置 Goal `memory_maintenance`、`skill_crystallize` → 改写成 `self_improve` 或归档。新装不走。改：删 FORMER 分支，遇到旧 key 报错。测试 `tests/goal_session.rs:3461`。同文件按 `policy_version` 重写内置 Goal 定义（`:149`、`:333`）是随包升级内置 Goal 的常设机制，**保留**，基线值就是当前值。
- **F24** `lib_opendan/src/protocol/agent_state.rs:157-170,216-218,269-273` 及消费点 — `state/perception/<sid>.jsonl` 里 11-08 之前的 Runtime 记录 → 照常解析、各处跳过。改成报错。测试 `tests/memory_component.rs:1296-1340`。
- **F25** `lib_opendan/src/protocol/goal.rs:1635-1638`（`context` 缺失按 Carry）、`protocol/behavior.rs:871-875`（12-04 关掉 self.md 之前冻结的 `self_text`）— 改成必填、删字段。
- **F26** `opendan/src/rootfs.rs:23,190-203,369-380,463,482,863` — `.meta/rootfs_sync.json` 的 `version` 读出不校验、每次直接写成 2；`Entry.origin` 为空表示旧条目。`:463` 新装会走（新 AgentRoot 靠这一行把 0 写成 2）。改：区分“文件不存在”和“存在但版本不是 2”，后者报错；`origin` 改必填。测试 `rootfs.rs:1003-1018`。`:786-791` 没有 `.meta/rootfs_base/agent.toml` 时的回退：手工准备的 AgentRoot 也会走，先不动（Q7）。
- **F27** `agent_tool/src/runtime_context.rs:198-275`（调用方 `agent_tool_cli_dev/src/lib.rs:89,123-140`）— Agent 身份的回退链：旧文件名 `.meta/agent_identity.json`、agent.toml 的 `owner_user_id` / `agent_id`、旧目录 `data/home/<owner>/.local/share/<agent_id>`。新装前三级都不命中。改：删旧文件名和旧目录两级；agent.toml 那一级先查有没有开发场景在用。测试 `runtime_context.rs:298,326,340`。
- **F28** `lib_opendan/src/protocol/runtime.rs:26-36` — 旧 runtime id `container`、`local` 当作 `private`。`container` 现在仍会写出（`buckyos-api/src/app_schema.rs:510,731`、`state/workspaces.rs:408`），不是旧格式，**保留**。`local` 有没有写入方要先查，没有就改成报错。
- **F29** `opendan/src/browser/groups.rs:598-618` — `state/browser/groups.json` schema 不同时警告、不恢复标签页：界面状态，保留。`:610` 只取 `default` 组、丢弃其余：先不动。
- Agent Memory（`agent_tool/src/agent_memory/mod.rs:250-298`）：major 不同拒绝、minor 不同只读，没有 1.x–3.x 的升级代码。**保留**。
- 没有发现兼容代码：nfs_server、smb_service、slog_server、llm_context、agent-did-object-lib。

### 3.4 Desktop、应用、工具（W 组）

- **W1** `src/frame/desktop/src/models/DesktopUIDataModel.ts:850-866`（调用在 838，删除小部件时写标记在 1070）— 给种子加入 System Info 小部件之前建的桌面补写 `System Info.widget`，并写标记 `users/{user}/desktop/default/system-info-widget`。新装只走“写标记”。改：删补写分支和这个标记键。测试 `tests/e2e/pages/system-info-widget.spec.ts:237,251,276`。
- **W2** `src/apps/text_editor/src/platform/settings.ts:13-18` — 设置的 `schema_version` 不检查。改：不是 1 就拒绝，key 不存在仍走默认值。`src/apps/text_editor/src/fs/recoveryStore.ts:62-72`：缺失或损坏的 `entry.json` 列为 incomplete 是保护未保存内容，保留；`format` 是别的版本时单独报错。
- **W3** `src/tools/buckyos-agent/lib/site/records.ts:122-125` — 读桶里的记录不检查 `buckyos.site.record/1`。照同目录 `store.ts:222,304,347,440` 的严格做法补上。`lib/site/pipeline.ts:400` 的 `data/state.json`（任务进度，可重建）：不符即重建。
- **W4** 浏览器本地的界面状态，丢弃重建：`src/frame/desktop/src/app/aiworkspace/state/recent.ts:93-97`（只有旧键时并进列表）、`src/frame/desktop/src/app/messagehub/api/local.ts:67`（没有 `draftAttachments` 的快照）。Desktop 的惯例是键名带 `.v1/.v2`，升版本后旧键不再读。
- **W5** 需 owner 定（Q7），都和 Rust 一侧成对：HTML 扩展的 `api_version` 2–7（`aiworkspace/ui/extensions/htmlRuntime.ts:41-49`、`ui/controls/data/binding.ts:65`）、Block 视图缺 `version` 当 1（`ui/blocks/registry.ts:367`）、模板缺 `category`（`ui/shell/dialogs.tsx:256,272`）、联系人的秒级时间戳（`components/network/relation.ts:35-39`）、AICC 路由追踪的字段别名（`api/aicc_mgr.ts:1922,1924`）。
- OpenDAN WebUI、node_active 前端没有这类代码。

### 3.5 需要翻转的测试

上面各条已列出对应的测试。翻转 = 同一份旧格式输入，断言从“能读”改成“被拒绝，且错误里有提示句”。不要直接删用例。前端 e2e 里大量夹具用旧的 `api_version` / `manifest_version`（`src/frame/desktop/tests/aiworkspace/*.spec.ts`、`tests/dv/aiworkspace.extensions.spec.ts`、`src/frame/aiworkspace/examples/`），只有 Q7 决定收敛版本时才要改。

### 3.6 同一版本号下后加的字段

`#[serde(default)]` 读旧记录的情况成类出现，逐个字段清不现实（buckyos-api 一个 crate 里就有两千多处 `serde(default)`，绝大多数是正常的可选字段）。已知有注释或 git 历史佐证是“为旧数据”的：

- 会话文件：`session_config/7`、`session_state/6` 从 10-10 起、`summary/3` 从 11-03 起没再升号，其间加的字段靠 default（`agent_tool/src/xllm.rs:2269-2272`、llm_context 的 `wrap_up_rounds*`、F25）。
- msg-center：`group_types.rs:797-798,712`、`group_sync.rs:267-270`。
- buckyos-api：`app_schema.rs:364-365,486-487`、`app_install.rs:39,483,1108,1599`、`app_mgr.rs:192-194`、`control_panel.rs:261-262`、`hybrid_sso.rs:752-753`、`msg_queue.rs:77-78`、`msg_center_client.rs:1377-1379,1433`、`task_dispatcher.rs:672`；scheduler 快照 `scheduler.rs:281-282,625-626`；K11。

处理办法由 Q2 决定：owner 同意加整体下限（U8）时，这一类不用动，开发期的整个安装在入口就被拒绝。不同意时，对上面列出的格式在基线提交里统一升一次版本号，旧数据由现有的严格检查拒绝。

## 4. 清单：其他仓库

### 4.1 安装器（I 组：buckyos-pack-installer、pve-pack-system）

在线脚本内嵌了离线钩子的拷贝，改共享钩子后要同步并跑同步校验（实现计划 §4）。

- **I1** 离线 DEB / RPM：`src/publish/deb_pkg/node_update.py:99-151` 的 `run_updater` 只返回 `recovery`。改：读 `status` 和 U7 的 `advice`，`uninstall_pre_release` 时显示提示句，不再说 “Node migration failed”。
- **I2** 离线 macOS、Windows：`macos_pkg/scripts/buckyos_preinstall:140-159`（失败直接 `exit 1`，没有文案）、`win_pkg/installer.nsi.in:392-403`、`win_pkg/scripts/offline_update.ps1:177-184`。同 I1；NSIS 的 “Reinstall the same build to resume” 只在可续装的失败里显示。
- **I3** 在线：`pve-pack-system:installer/linux.sh:555-568,779-811,878-883`、`macos.sh:845-866,919-924`、`windows.ps1:1817-1834,1929-1937`。同 I1。另查一件事：`unsupported_schema`（`recovery = unchanged`）之后有没有留下待续装记录，使之后只能“重装同一构建”；有就清掉。
- **I4** BuckyOSApp：`src/features/nodeBackup/view.ts:59-99`、`src/i18n/translations/zh.ts:870,884-885` 及其他语言 — `unsupported_schema` 现在只有“备份比本机新”和“{{module}} 不能使用这份数据”两种说法。按 U7 的 `advice` 加“开发期数据”的文案。`node_backup/runner.rs:66-67,208-223` 的 `UpgradeRequired`（本机 BuckyOS 没有 `node_updater`）文案同步。
- **I5** 让“卸载旧版本”走得通（Q3）。答复前先做不加机制的做法：提示句后面按平台写明要删的目录；`sdk/zh_CN/enterprise/deploy.md` 的升级一节写清楚；在 VM 上验证每个平台“卸载 + 删目录 + 安装正式版”能回到待激活（V4）。同时验证目标版本的 `node_updater reset` 对开发期数据能不能用（它是现成的“回到未激活”入口，BuckyOSApp 的重置调的就是它），结果写进实施记录。
- **I6** 旧安装形态的识别，改成报错（带提示句）并删掉处理代码：
  - macOS 旧 LaunchDaemon / LaunchAgent（`buckyos.service.plist`）：`macos_pkg/scripts/buckyos_preinstall:5-6,96-125,140-159`（停掉、改名、失败时恢复）、`buckyos_postinstall:12,72-74`；在线脚本里的拷贝 `macos.sh:1019-1303`。
  - Windows 旧服务 `buckyos`（2026-01 到 09 的 NSIS 创建）：`win_pkg/scripts/offline_update.ps1:22,34-62`、`windows.ps1:1347-1411`。
  - 没有 `etc/product.json` 时推断旧安装为 full：`macos_pkg/scripts/desktop_mode.zsh:107-110`、`win_pkg/scripts/install_mode.ps1:17-28`、`macos.sh:982-1014`、`windows.ps1:377-388`。注意在线卸载会删 `product.json`，“有卸载回执”这一支要留。
  - Windows 旧注册表名、App 的旧位置：`windows.ps1:708-726,737-739,1710-1747`。只经旧名找到的安装报错，现行名保留。
  - 在线清单的 `installer_min_version` 1、2 分支（`bin/onlinepack.py:480` 现在只写 3）：`linux.sh:691,718,769,780,861`、`macos.sh:717,743,835,866,909`、`windows.ps1:353,357,1877-1879,2019-2023`；没有 `# BuckyOS stop interface: 1` 标记的旧停止脚本（`windows.ps1:1322-1345,1431-1437`）。改：清单不是 3 就拒绝。
  - macOS 的旧程序路径 `bin/node-daemon/node_daemon`（`macos.sh:238-267`）。
  - 相应的测试：`pve-pack-system:tests/test_online_installer.py:151-230`、`test_online_macos_installer.py:224-239`、`test_desktop_modes.py:109,141`、`windows_*_checks.ps1`（位置见各文件里对旧服务、旧注册表名的断言）、`src/publish/tests/test_make_local_win_installer.py:40-66`。
- **I7** 过时的文档：`src/publish/readme.md:135-141` 仍写 postinstall 会搬 `start_config.json`。实现计划 §4 同样过时（B5）。
- 需 owner 定（Q8）：没有 `.online-installed-cluster` 时从 `etc/machine.json` 推断集群（`linux.sh:635-653` 等，离线包转在线也走）；没有 `etc/product.json` 时按 full（`linux.sh:739`、`node_update.py:94-96`）；已装版本读不出时的 `unknown`。先不动。
- buckyos-devkit：`src/config_builder.py:136`、`src/perpare_installer.py:105-111` 按旧位置写或删 `etc/start_config.json`，没有入口引用。删掉。

### 4.2 BuckyOSApp 本地数据

- `src-tauri/src/did/store.rs:16-17,57-63,82-106,154-170,211-213` — 钱包 vault 的版本迁移（`version < 2` 时反推 SN 用户名并回写）和运行时回退。
- `src-tauri/src/zone/secret.rs:81-140`（macOS）— 旧的每 Zone 三个钥匙串条目首次读取时并成一个（11-30 加）。
- `src/features/did/ownerZoneBinding.ts:46-67`、`zoneBindingStatus.ts:70-77` — owner 文档没有 `zone_binding_model_version` 时按旧模型（SN / BNS 上的账号数据，属协议）。

vault 里是助记词密文，“卸载旧版本”对客户端意味着丢身份。这条规则适不适用于客户端由 owner 定（Q5）；答复前不动客户端的迁移代码。

### 4.3 buckyos-websdk

- `src/account.ts:37,46-47` — localStorage `user_info` 里只有 `show_name` 时回退。丢弃重建（下次登录即重写）。
- `src/content.ts:283-286,299` — 读 `system/content_registry`、`users/{user}/content_defaults` 不检查 `schema_version: 1`。补检查。
- 和 Rust 成对、归 §6 的：`keyScope` 的别名 `buckyos:scopes`、OwnerDocument 的 `displayName` / `full_name`、`zone_binding_model_version`、`manifest_version` 1–6（`src/aiws_ext.ts:28-33`）、SN 的旧挂载点 `/kapi/sn/bns`（`src/sn_client.ts:231-245`）。
- websdk 先推，buckyos 再跟。

### 4.4 依赖仓库（D 组）

三个仓库自 `[audited_sources]` 记录的提交以来，登记的 13 个源文件没有改动。

- **D1** cyfs-ndn `src/named_store/src/ndm.rs:37,58`、`src/fs_daemon/src/fs_daemon.rs:54,75,101,105,107,109` — `storage/named_store.json`、`etc/fs_daemon.json` 的字段别名。和结构体同一次提交出现，没有任何写入方用过，是宽松的备选拼写。删掉；和 U3 一起。
- **D2** cyfs-ndn `src/named_store/src/store_db.rs:215-216` ✔ — `chunk_state` 的旧值 `incompleted` 当 `New` 读（注释“向后兼容：旧数据库”）；`:222`、`:273` 未知状态当 `NotExist`。Desktop 会用这个库。改成报错。`src/named_store/src/gc_types.rs:128-146` 的 `ItemState::Incompleted` 没有构造方，一起删。
- **D3** cyfs-ndn `src/fs_meta/src/fs_meta_service.rs:564-662` ✔ — 每次打开都跑 `migrate_schema`：补 `ref_by` 列、重建 dentries 表（靠对建表语句做字符串匹配判断）、把早期的 symlink 行转成 `legacy-inode:<id>`（`:4769-4772` 读的时候也认）。Desktop 不跑 fs_meta，但 `node_updater` 登记了 fs-meta reader。改成报错。`:649-662` 每次打开重算 `nodes.ref_by`：如果只是给旧库回填就删，当自愈用就移出 `migrate_schema`，读代码后定。
- **D4** cyfs-ndn `src/named_store/src/store_db.rs:414` — `chunk_items.progress` 是遗留列，恒写空串。发布后就成了基线的一部分。发布前删列还是留着由 owner 定（Q6）。
- **D5** cyfs-ndn `src/package-lib/src/meta_index_db.rs:373-390` — 同一个 metaobjid 按三种键形式逐个查。先查现在的发布工具往索引里写哪一种，再定。`:147-223` 已经是报错。
- **D6** buckyos-base `src/name-client/src/identity_mgr.rs:1190-1212`（keyref 文件没有 `schema` 也接受）、`:280-295,677-697`（`<usage>.metadata.json` 的 `schema` 不校验）。`local/identity`、`security` 在备份范围内。改成必填并校验。
- **D7** buckyos-base `src/name-lib/src/user_profile.rs:382,389,459,466` — `id`→`did`、`displayName`→`display_name` 的别名。纯本地的 UserPrivateProfile 删别名（和 K7 一起）；可对外发布的 UserProfile 归 §6。
- **D8** buckyos-base `src/name-client/src/resolver/store.rs:271-299` — 收件箱的旧文件名 `{did}.doc.json`。这是缓存，直接删这个分支。测试 `:451-470`。
- **D9** cyfs-gateway：没有落盘数据的升级代码。`src/components/cyfs-sn/src/sn_device_info.rs:321-340` 发现旧表直接 DROP（SN 的数据不随 Desktop 迁移，告知 SN 的维护者即可）。网关配置的字段别名、rtcp 的旧配置写法是配置文件的写法，面向手写，见 §6。
- 提交顺序：依赖仓库先提交并推到 main，buckyos 更新 `Cargo.lock`，再回填 `[audited_sources]`（B2）。

### 4.5 保留不动的（卸载侧）

`pve-pack-system:installer/uninstall.sh:232-255`、`uninstall.ps1:26-43,395-402`、`src/uninstall.py:31-40,181-192,417-422`、`buckyos-api/src/node_control.rs` 里对旧 LaunchDaemon 的检测、报错和停止时的 bootout。安装侧改成报错后，`node_control.rs:2190-2200` 等处文案里的 “reinstall” 要去掉。

## 5. 没登记的落盘数据（R 组）

`audit-node-readers.py` 只看已登记的文件。下面是这次排查顺带收集到的、`readers.toml` 没有的落盘数据，不保证全。每一项要做一个判断并落实：

- **登记**：会跨升级保留、读不懂会出问题的数据。加 `[[reader]]`（或并进已有 reader 的 `areas` / `audit`），reader 校验版本标记；没有标记的在基线提交里加上。
- **声明为可重建**：确认不在备份范围、服务读不懂时丢弃重建，在 `readers.toml` 的 `[review].conclusion` 里记一句。
- **用户文件**：原样保留，不登记。

注意 `data/` 整个目录在备份范围里：没登记的数据会被原样带进备份和恢复，没有任何校验。

system-config：

- `system/scheduler/snapshot`、`system/scheduler/install_plan_executions/*`、`system/install_settings`、`system/product`、`system/agent_slot`、`system/user_groups/<id>`、`system/content_registry`、`system/control_panel/pre_install_apps/*`、`system/ext_tools/desired/<id>`、`system/ext_tools/feed/*`、`nodes/<node>/ext_tools*`、`nodes/<node>/model_runtime/*`。
- `services/{verify-hub,msg-center,repo-service,nfs-server,aiworkspace,homestation,local-models}/settings`（多数没有版本标记）。
- `services/control_panel/` 下：`user_invites`、`user_invite_receipts`、`system_invite_issuers`、`did_bindings`、`resource_share_*`、`owner_records` / `owner_operations` / `owner_shares`、`app_mutations`、`agent_names`、`agent_executors`、`settings/{locale,pikg_staging}`（11-23 的 review 已经记了这批没登记）。
- `users/<id>/`：`main_agent`、`content_defaults`、`object_aliases`、`resource_bindings`、`federation_app_consents`、`agent_templates`、`desktop/default/{appearance,system-info-widget}`、`agents/<agent_id>/{settings,profile,info}`。

文件：

- 节点本地：`etc/node_identity.json`（`preflight.rs` 会读，但不是任何 reader 的 area；K1 之后尤其要登记）、`etc/sn_zone_info.json`、`etc/node_gateway_params.json`、`local/node_daemon/` 下的 `domain_state.json`、`node_executor_acl.json`、模型运行时的 `models/*.json` / `*.engine.json`、`tools/online/<item>.json`。
- 身份目录：`local/identity/<dir>/*`、`security/<dir>/*`（私钥 PEM、`<usage>.fullchain.pem`、`<usage>.metadata.json`、`<usage>.keyref.json`，格式在 buckyos-base，D6）。
- 网关：`data/var/cyfs_gateway/` 下的 `certs/acme_account.json`、`certs/<host>/refused_orders.json`（11-24 新增）、`device_online.db`（没有版本标记）、`self_certs/`、`token_key/`。
- named store：`storage/<store>/named_store.json`、`chunks/`、`objects/` 的文件布局；`bin/**/pkg.cfg.json`、`pkgs/env.lock`。
- AIWorkspace：`data/aiworkspace/trash/`、工作区目录里两个 sqlite 以外的文件（`runs/<run_id>/work/**`、`cache/llm_map/…`、`session/baseline.json`）。
- AICC：同一个库里各 JSON 列的格式定义在 `storage/routing.rs`、`api_token.rs`、`voice.rs`、`policy/catalog.rs`、`policy/transfer.rs`、`execution/mod.rs`、`provider/inventory.rs`，`audit` 只列了 `mod.rs`、`policy.rs` 和三份 .sql，要补；`etc/aicc/driver_metadata/local/`。
- OpenDAN AgentRoot：`state/runtimes/*.json`（version 5）、`state/workspaces/*.json`（version 2）、`state/perception/*.jsonl`、`state/artifacts/**`、`state/notifies/*.json`、`state/deliveries.jsonl`、`state/browser/{groups.json,sign_ins.json,visits.jsonl,things.jsonl}`、`.meta/{rootfs_sync.json,identity.json,rootfs_base/agent.toml}`、`skills_drafts/*/draft.json`、`sync/<task>/*`；会话目录里的 `todos.json`、`usage.jsonl`、`static.json`、`runs/<id>/run.json`、`transfers/`；Goal 作业的 `data/`（`hs-scan.state/1`、Topic 的 `topics/<thread>/…`）。
- msg-center：`data/msg-center/tg_sessions/`。nfs-server：`data/.fsdb/` 下的 `copy-locks/`、`staging/`、`ndm_uploads/`、`mnt/`，filedb 的 `kv` 表里的 `mounts`（JSON，没有版本）。
- 日志库：`logs/<service>/log_meta.db`、slog_server 的库，完全没有版本标记。倾向声明为可重建。

桶（应用数据）：

- `homestation/spider`（`buckyos.spider/1`、`buckyos.site.feed/1`、`.article/1`、`.reading/1`、`.source/1`、`.record/1`，写入方 `src/tools/buckyos-agent/lib/site/`）；HomeStation 的 `published` / `entries` / `following` / `following-entries`。
- `user/aiworkspace/<owner>/{assets,objects,exports,library}`、`user/aicc/<user>/{outputs,inputs}`、msg-center 的 `messages` / `attachments` / `collected`、control-panel 的 `wallpapers` / `agent_templates` / `packages` / `package_objects` / `pikg_staging`、nfs-server 的 `shares` / `preview-cache` / `public-objects` / `public-cache`、repo-service 的 `packages`、Agent 的 `artifacts`。

不用登记的：浏览器本地存储、缓存（`local/did_docs/`、`addr-rtt.redb`、网关的 `config_cache` 和 `*_saved.json`，备份已跳过）、CLI 在开发者机器上的 `~/.buckyos_tool/`。

## 6. 协议格式：列出来，默认不动

这些格式会被别的系统读到，原则上要一直向下兼容。下面是其中“为开发期写法留的分支”，由 owner 逐条定要不要趁基线清掉（Q7）；没有答复的一律保留。

- DID 文档：`keyScope` 的别名 `buckyos:scopes`（buckyos-base `name-lib/src/user.rs:68`、`zone.rs:569`、`device.rs:107`、`agent.rs:65`）；`display_name` 的别名 `full_name` / `displayName`（`user.rs:73`、`did.rs:789-794`）；没有 zone 绑定版本的 OwnerConfig 判为 Legacy（`user.rs:25-33,195-205`）；已废弃的 `mini_version_seq`（`user.rs:57-59,276-284`）；ZoneDocument 可缺省的 `version_seq`（`zone.rs:542-586`）；ZoneBootConfig TXT 里不带 `@net_id` 的 ip（`zone.rs:193-335`）。
- DID 文档的 HTTP 解析：旧路径路由和旧响应体（buckyos-base `name-client/src/web_provider.rs:37-65,155-160,312-320`、`resolver/http_doc.rs`）。
- 标准对象：ObjId 同时接受 base32 和 `type:hex`（两种都在用）；msgobj 的未知 content format 回退；PackageMeta 可缺省的 `version_tag`、`deps`。
- RTCP 包的 `stream_id` 别名；SN 的旧接口路径 `/kapi/sn/bns`（cyfs-gateway `cyfs-gateway-api/src/sn_client.rs:21,75-92`，websdk 有镜像）。
- HomeStation 已签名对象里的 `cyfs://` entry（F15 的后半）。
- AIWorkspace 的包和控件版本：`manifest_version` 1–6、host API 2–7、宏 `api_version`、Commit `protocol_version` 1.0 / 1.1。1–5 只在开发期出现过，仓库示例还在用。
- kRPC：AICC 的 `policy.upsert/list/get/delete` 与带 `group_id` 的 token；msg-center 拼错的方法名 `reaload_settings`、session-only 的 `ui_session_states`；AICC 任务结果的两种形状（`src/kernel/workflow/src/adapters/aicc.rs:416`）。
- 配置文件的写法（面向手写）：cyfs-gateway 的配置字段别名（`rtcp_stack.rs:2362-2410`、`tls_stack.rs:994-1037`、`config_parser.rs:549-711`）、rtcp 的旧身份配置写法（`rtcp_stack.rs:1563-1650`，SN 配置在用）。

看着像兼容、其实不是，排查时可以跳过的几类：上游协议的方言（`legacy-openai-chat-completions` 等）；`bincode::config::legacy()`；用户功能里叫 migrate 的（AIWS 字段类型迁移、控件升级、`credit.export/import`）；`sdk_version == None` 的“兼容 App”；任务 schema、workflow DSL、邀请凭证里的业务版本号；缓存不符即重建；崩溃恢复和一次性种子；中断续装的记录（`.offline-pending`、`.online-pending.json`）；操作系统和发行版的分支。

## 7. 基线文档与登记的初始化（B 组）

这一组在代码冻结之后、打发布 tag 之前做，顺序固定。

- **B1 复核到发布提交。** 在仓库根目录跑 `python3 .github/scripts/audit-node-readers.py`，逐个 reader 核对：`schema` 一栏写的值和代码实际写入的值一致（常量位置见各 reader 的 `audit`；U4 就是这一步该查出来的）；`audit` 列全了定义这份格式的源文件；§5 里决定登记的数据已经登记。依赖仓库用 `--dependency ../cyfs-ndn` 等分别看。
- **B2 更新 `[review]` 和 `[audited_sources]`。** `commit` 写复核覆盖到的 buckyos 提交（完整 SHA），`date`、`changed` 写当天，`conclusion` 写明：这是基线；开发期格式一律拒绝；哪些数据声明为可重建。`[audited_sources]` 写发布构建的 `Cargo.lock` 解析到的三个提交，构建时不能再有 “Review Desktop reader formats” 警告。
- **B3 第一份发布记录。** 新建 `product/buckyos_desktop_installer/Node Updater 发布记录.md`，每个正式发布一节，基线是第一节。内容从发布构建的 `bin/node-updater/release.json` 抄，不手写：版本与构建号、tag 和提交、三个依赖仓库的提交、`minimum_app_sdk`、每个 reader 的 schema（表格）、`[review]` 的三项、备份格式（`buckyos.backup.v1`）、在线清单的 `installer_min_version`。文首写明规则：比基线早的格式不支持；之后每个版本前按设计 §5 复核并在这里加一节。
- **B4 基线数据样本。** 用发布构建在三种宿主系统上各装一个 Zone，按发布前测试计划跑一遍让各模块都落盘，然后 `node_updater export` 导出全量备份。备份里的 `backup.json` 带着来源构建和各 reader 的 schema，就是基线的 Raw Data（`notepads/兼容性思考快速手册.md` 要的那批）。下一个版本的验收：新版本的 `node_updater inspect` 和 `import` 对这份备份必须通过。样本放哪里由 owner 定（Q6）；另在 `src/kernel/node_updater/tests/` 下放一份小样本（新装、刚激活的 Zone，去掉 chunk 和个人文件）加一条测试，断言当前 reader 能通过它。现有的 reader 测试用 `include_str!` 引用实时的 .sql，格式一改期望值跟着变，查不出不兼容。
- **B5 更新设计文档。**
  - 设计 §6：“当前没有需要兼容的历史发布版本”改成“基线是 <版本>，见发布记录；更早的格式返回 `unsupported_schema` 并提示卸载”；结果表补 U7 的字段。
  - 设计 §5：加 §1.3 的三条规则；复核步骤里加“对照发布记录最后一节的 schema”“用基线样本跑一遍”“复核后给发布记录加一节”。
  - 实现计划：§1 表里的版本号已经过时（AICC 写的是 3，实际 10；HomeStation 写的是 3，实际 4），改成指向 `readers.toml`，不再抄数字；§1 Node Daemon 一行的“包括旧 `start_config.json` 的位置迁移”、§4“同步修正覆盖范围”里的“平台 postinstall 还会处理 `etc/start_config.json` → 安全目录”“将旧配置的位置迁移交给其 reader”删掉；“核对范围”的提交号注明是立项时的快照。
  - `sdk/zh_CN/enterprise/deploy.md` 升级一节：写明基线之前的版本不能覆盖升级，以及怎么卸载干净（只改中文稿，译文按 `harness/SKILLS/doc-translate/` 重新生成）。
  - `notepads/兼容性思考快速手册.md` 第一条“Beta2.2 是基线版本”按 Q1 的答复核对。

## 8. 流程文档（P 组）

下一个版本的 review 要靠这些文档提醒到每个改代码的人。

- **P1** `AGENTS.md`：第 3 行“默认处于允许 breaking change 的开发阶段，除非任务明确要求，不做旧版本兼容实现”、“通用处理原则”里的“默认处于开发阶段，除非明确要求，不要做任何向下兼容实现”“除非明确要求，不做兼容性处理”。改成：基线之后落盘格式和协议格式不能随意改；改落盘格式按 §1.3 做；“不做兼容”只适用于还没发布过的新数据。三个依赖仓库和 websdk、BuckyOSApp 的 AGENTS.md 里有同样说法的一并改。
- **P2** `harness/trigger_rules.md` §3.2：“明确当前是否仍处于‘无需兼容’的开发阶段”改成基线之后的检查项：版本标记已升、`readers.toml` 已更新、`node_updater` 里有转换和基线样本测试、发布记录待更新。`harness/Service Dev Loop.md` §7.2（`:228`、`:509` 两处“无需兼容”的开发模式）和 `harness/checklists/System Service Delivery Checklist.md`（“已有持久数据格式文档”一项后面加“已登记到 readers.toml”）同步。
- **P3** `src/apps/jarvis_agent/agent/cmd_skills/buckyos_dev_release/references/releases.md` 第 8 行：发布步骤里加“更新发布记录”“用基线样本验收”。按 AGENTS.md 的 cmd_skills 联动规则核对 `buckyos_admin/references/diagnosis.md` 里提到 `node_updater` 的地方。
- **P4** `audit-node-readers.py` 可选的小改进：对比 `--identity` 的 schema 和发布记录最后一节，列出变了的 reader。不做也不影响流程，owner 没要求就不加。

## 9. 待 owner 确认

每条后面是答复前先按的做法。

- **Q1** 基线版本的版本号、构建号、tag 名是什么？现在 `src/VERSION` 是 `0.7.0`，`notepads/兼容性思考快速手册.md` 写的是 Beta2.2。——先在文档里写占位符 `<基线版本>`，B2–B3 等到有 tag 再填。
> 用0.7.0 ，beta2.2是 0.7.0 版本的友好名称。每次正式发版后（一般一周一次），版本后会逐步变成 0.7.1 ，beta2.3 ... 
- **Q2** 要不要在 `node_updater` 加一个整体下限（U8）：来源构建早于基线就整体拒绝？好处是 §3.6 那一类不用逐个处理，开发期的安装在一个地方、用一句话被挡住。不加机制的做法是：只靠各格式自己的严格检查，并在基线提交里把 §3.6 列出的格式统一升一次版本号。——先不加，§3.6 也先不动，等答复。
> 可以。node-updater要拒绝一些旧测试用户的老数据，这部分用户不超过50人，没必要让正式包承担这个永久代价
- **Q3** “卸载旧版本”具体让用户做什么？现在卸载默认保留数据和身份。可选：(a) 不加机制，提示句里写明删哪个目录；(b) 在线卸载脚本加一个连身份一起删的选项；(c) 让用户用 `node_updater reset`。另外：要不要提醒用户先把 `data/home/<用户>/` 里的个人文件拷走？——先按 (a) 做，并验证 (c) 是否可用（I5）。
> 提示 数据不兼容，需要彻底卸载 即可，早期用户都是工程师能明白的
- **Q4** 提示句的文字（§1.2）要不要改？——先用 §1.2 的。
> 如上
- **Q5** 这条规则适用于 BuckyOSApp 的本地数据吗（§4.2）？vault 里是助记词密文，拒绝旧 vault 等于让用户丢身份。——先不动客户端。
> 适用。不过buckyos app的兼容性审查更严格（那边改动很少可以逐版本审核)
- **Q6** 基线数据样本（B4）放哪里：全量备份不进 git，放发布资产还是内部存储？仓库里那份小样本可以接受多大？cyfs-ndn 的遗留列 `chunk_items.progress`（D4）发布前删不删？——全量备份先放本机并在实施记录里写路径；小样本控制在 1 MB 以内；遗留列先留着。
> 能删的都删除。样本数据用独立repo （https://github.com/buckyos/buckyos-data-samples）
- **Q7** §6 列的协议格式兼容分支，哪些趁基线清掉？尤其是 AIWorkspace 的 `manifest_version` 1–5、host API 2–6（清掉要同时改 Rust、websdk、Desktop、仓库示例和大量 e2e 夹具）。——全部保留。
> 保留schema的版本号，但对node-upater来说，之前的版本全都不兼容了。
- **Q8** 外部输入的宽松读取保留吗：第三方 AppDoc 的 `rdb_instances` 缺省值（K6）、离线包转在线时从 `machine.json` 推断集群和缺 `product.json` 按 full（§4.1 末）？——保留。
> 保留
- **Q9** `etc/*.zone_lkgs.json`（K2）算必须读懂的数据还是缓存？`node_updater` 现在按前者拒绝，node_daemon 按后者丢弃重建，要统一成一种。——先按前者，改 node_daemon。
> 按你的建议
- **Q10** AICC 读不出的在途任务记录（F3）：继续改写成 failed，还是报错（会挡住 AICC 启动）？——继续改写。
> 都是全新安装，AICC不应该有在途任务

## 10. 实施顺序

1. **G 组（通用）**
   - G1：`buckyos-api` 里定义提示句和拼接函数。
   - G2：现有的拒绝路径接上提示句：`buckyos_sqlite_schema` 的 “unsupported SQLite schema …”、HomeStation `db.rs:84-92`、AICC 的 `UnsupportedSchema`、sled 的两处、OpenDAN 各处严格检查、msg-center 联系人（`contact_mgr.rs:1855-1860`）、K3。
2. **U4**（登记与代码不一致）和 **K1**（node_identity）。这两条不依赖任何答复。
3. **U7**，然后 **I1–I4**：先让用户在安装器里看到正确的话。
4. **U1–U3、U5、U6**，同时做成对的 F1、F6、F7、D1。
5. **K 组、F 组、W 组**其余各条，一个模块一次，测试同时翻转。
6. **D 组**：依赖仓库先提交推送，buckyos 更新 `Cargo.lock`。websdk 同理先推。
7. **I5、I6**：卸载路径和旧安装形态。
8. **R 组**：补登记、补版本标记。
9. 代码冻结后做 **B 组**，再做 **P 组**，然后打 tag。
10. **V 组**验收贯穿各步，V2、V3、V4 在打 tag 之前必须全过。

改动跨九个仓库。提交和推送等 owner 说了再做；每个仓库的改动分开，提交说明里写受影响的手册和文档（AGENTS.md 的完成条件）。

## 11. 验收（V 组）

- **V1 单测。** `cargo test -p <改到的 package> -- --test-threads=1`；`node_updater` 的全部测试；`uv run python -m unittest discover -s tools/tests -p 'test_*.py'`；`src/publish/tests`、pve-pack-system 的 `tests/`、websdk 和 BuckyOSApp 各自的测试；`python3 .github/scripts/test_audit_node_readers.py`。
- **V2 当前版本的数据能通过当前版本的 updater。** 全新安装并激活一个 Zone（`uv run start.py --all --wipe-data`），跑一遍主要功能让各模块落盘（至少：AIWorkspace 建工作区并装一个控件包、AICC 调一次、MessageHub 建群发消息、建一个 Agent 并对话、HomeStation 发一条、Files 上传、装一个应用、装扩展包）。停服后跑同一构建的 `node_updater migrate`：必须 `success` 且 `changed_areas = 0`。再跑 `node_updater export`：必须成功。这一条现在预计不过（U4）。
- **V3 开发期数据被拒绝，且数据不动。** 清理之前，先从现在的开发 Zone 留一份数据目录的拷贝（本机 `/opt/buckyos` 有 11 月的数据）。清理之后用它验证：覆盖安装返回 `unsupported_schema`、`advice = uninstall_pre_release`、安装器显示提示句；`recovery = unchanged`，数据区逐文件摘要不变；旧服务能重新启动。另外逐项验证：`etc/start_config.json` 在旧位置、AICC 库标记为 5、`library.sqlite` 版本 1、`node_identity.json` 的 schema 改成 v1（node_daemon 报错退出，不进激活页）。
- **V4 卸载后能装上。** Linux、Windows（VM 113）、macOS（VM 114 或 M4 那台）各走一遍：有开发期数据的安装 → 按提示句卸载 → 安装正式版 → 进入待激活 → 激活成功。在线和离线安装包都要走。
- **V5 环境重置。** 清理之后，下列环境里的开发期数据会让服务起不来，需要清空重装：本机 Zone、PVE 上的三 Zone 环境（VM 300–303）、Windows 和 macOS 测试 VM、Apple Silicon 测试机、RTX 3060 测试 VM、demo.buckyos.io。动 demo 和共用的测试环境之前先问 owner。
- **V6 CI。** `verify-staged-updater.py` 按 U1 改完后三个平台的 build 都过；`release.json` 里 `review.commit` 是 B2 写的提交。
- **V7 文档。** `python3 src/tools/doc_translations.py check` 列出要重新翻译的文章；流程文档里搜不到“无需兼容”“不做兼容”的旧说法（或只剩限定了适用范围的）。

没有跑的验收在实施记录里写明，不能当成通过。

## 12. 实施记录

（实施时在这里追加：实际改动、与本文不一致的地方、没做的和原因、验收结果。）

### 12.1 2026-12-06：按 owner 答复实施（未提交）

**对答复的理解**（写给各子任务的共用约定）：

- Q2 同意 U8，§3.6 不再逐个处理。Q6“能删的都删”：判断标准是“当前版本全新安装、正常使用时会不会走到这段代码”，走不到就删，包括原来写“先不动”的 F3、F4、D4、F29。Q7：协议格式的版本号和读取分支保留；只存在于本地存储、只可能来自开发期数据的分支按 Q6 删。Q8 优先于 I6：缺 `product.json` 按 full 保留。
- Q3/Q4 提示句改成：`Incompatible data: it was written by a pre-release build of BuckyOS. Uninstall BuckyOS completely, including its data, then install the official release.`；界面中文：`数据不兼容：这些数据由正式发布前的 BuckyOS 写入。请彻底卸载 BuckyOS（包括数据），再安装正式发布版。` 不写各平台要删的目录。
- 数据比当前版本新（降级）时，报错不带这句提示。

**U8 的实现**：没有用构建号比较——开发期构建也是 `0.7.0+build…`，本机开发构建是 `0+build…`，分不出来。改为把 `system/buckyos_info` 的 `schema_version` 从 1 升到 2 当 ver0 标记（`BUCKYOS_INFO_SCHEMA_VERSION`）；kernel-config reader 对“已激活（system-config 里有数据）但没有这条记录”的 Zone 也返回 `unsupported_schema`。设计 §6 已写明。

**G1**：`buckyos_api::completed_install::{PRE_RELEASE_DATA_HINT, pre_release_data(area, found, expected)}`。不依赖 buckyos-api 的 crate（`buckyos_sqlite_schema`、BuckyOSApp、各 TS 模块、安装器）各放一份同文本常量。

（各组的落点、测试、遗留见 12.2 起。）

### 12.2 各组落点（2026-12-06，未提交）

7 个并行子任务共用一棵工作树，各组摘要如下；行号以提交时的树为准。

- **U（主会话）**：U8 见 12.1。备份类命令（export / import）遇到开发期数据时也带 `advice`：`backup/export.rs`、`import.rs` 把 reader 报出的 `source_build` 带进报告，`main.rs` 的 `Advice::of_build` 按它判断；新增合约测试 `backing_up_pre_release_data_says_what_to_do`（真实 export，断言 `unsupported_schema` + `uninstall_pre_release` + 目标目录为空）。U3 见 D 组、U5 见 AIWS 组。`readers.toml`：kernel-config 的 `schema` 改为 `buckyos_info 2 (ver0 marker), …`，tool-receipts 改为 `buckyos.ext_tools.install/1`（原文与常量不一致）。
- **K**：K1 `device_identity.rs` 的 schema 去掉 default，node_daemon `local_node_identity()`：不存在 → 激活，存在读不懂 → 带提示退出。K2 `load_last_known_zone_state_in` 改返回 `Result<Option>`，读不懂启动失败（refresh 只警告不覆盖；owner/身份不匹配仍按无缓存）。K4 `app_id` 必填、删 `same_app`（control-panel 停用墓碑的 `app_id: ""` 仍可读）。K5 `read_receipt`，`prepare()` 和 CLI `status` 都检查回执。K6 `parse_spec_rdb_instances`：`services/*/spec`、`users/*/apps/*/spec` 的 version/partitions 必填，第三方 AppDoc 的缺省值保留（Q8）。K7 只认 `id`；`profile_keeps_did` 拒绝带 `id` 键。K8 root 拥有的 executor 报错、不改名，BuckyOSApp 的拷贝同步。K9 `read_install_record`。K10 `local_models_node()` → `Result`，多节点报错并跳过本轮模型调度。K3、K12 只改文字，K11 不改。G2：sqlite_schema、sled_provider、kmsg、task_manager、dispatcher、node_executor。
- **F**：F1 AICC 删 3–9 升级链，3–9、2、无版本号但有表 → `UnsupportedSchema`（带提示），>10 普通报错；`policy.rs` 删 `V3_TABLES`。F2、F4 去掉 default（`skip_serializing_if` 保留）。F3 读不懂的在途记录 → `UnsupportedSchema`，`recover()` 失败、记录不动。F11 msg_center / repo_service 的 DDL 移到建库，`on_open` 不再执行 DDL；SQLite 不再执行 spec 里的覆盖 DDL（Postgres 照旧）。F12 `standard_text` 必填。F13 `group_record_schema`。F14 带 `user:` 前缀的绑定记错误日志并跳过，`user.set_msg_tunnel` 也拒绝这个前缀。F15 删 `get_entry_at_path`。F16 HomeStation settings 解析失败报错。F17 local-models schema 不符报错。F5、F18 不动。
- **AIWS**：F6 删 `FROM_V1`，版本 1 被 `initialize` 拒绝。F7 后加的表和索引并入 `DOC_DDL` / `LOCAL_DDL`，`open()` 不执行 DDL；新装结构不变，不升版本号。U5 node_updater `workspaces()` 按 DOC_DDL / LOCAL_DDL 校验。F8 `services/aiworkspace/settings` 缺失或读不懂 → 带提示退出。F9 先 `require_workspace_storage` 再写 runs；列表类路径打不开的工作区记错误日志跳过。没有 `commit_deltas` 的 Commit：删掉容忍分支，`get_changes` 返回 `UNSUPPORTED_VERSION` + 提示。
- **OpenDAN**：公共 `fsutil.rs` 的 `read_marked_json_opt` / `read_schema_json_opt`、`OpenDanError::pre_release`。F19 删 `SessionReadonly`，会话 config/state/summary/binding 读时校验 → `RecoveryBlocked` + 提示（退出码 6）。F20–F29 照清单做；F26 `load_manifest` 不存在 → 空 v2，非 2 → 报错；F27 只读 `agent.toml` 的 `[identity]`；F28 只映射 `container`；F29 删 default 组过滤。Agent Memory major 不符报错。G2：todo_tools、xllm run record / runtime protocol、`runtime/node.rs`、llm_context 快照。
- **W**：W1 删 `ensureDefaultSystemInfo` 和标记键。W2 Text Editor settings `schema_version !== 1` 报错，恢复记录 `format` 不是 `recovery/1` 报错。W3 site record 检查 `buckyos.site.record/1`，pipeline `state.json` 不符就丢弃重建。W4 `recent.ts` 不再合并 `aiworkspace.recent`；MessageHub 本地快照形状不对就丢弃。W5 不动。websdk：`account.ts` 删 `show_name` 回退，`content.ts` 的 `readSchemaV1`。
- **D**：D1 删 ndm / fs_daemon 的旧字段别名。D2 chunk 状态未知值报错。D3 删 fs_meta 的 `migrate_schema`（改 `check_schema`）和打开时重算 `ref_by`。D4 删 `chunk_items.progress` 列。D5 meta_index 只按 `pkg:<hex>` 查。D6 keyref schema 必填、x509 metadata 校验 schema（文件名是 `<usage>.meta.json`；`X509Metadata.schema` 仍是 `Option`，改 `String` 会破坏 control_panel 测试和 cyfs-gateway）。D7 `UserPrivateProfile` 删 `id` / `displayName` 别名。D8 收件箱只认 `{did}.{doc_type}.doc.json`。D9 不改。顺带修了 node_updater named-store reader：从 09b83b527 起算了 expected 却没比对，补 `verify_schema`。U3 删 `sql.rs`、`export.rs`、`convert.rs` 里的别名。
- **I**：I1–I3 三个平台的安装器和 `node_update.py` 按 `advice` 显示提示句；`unsupported_schema` 且 `recovery = unchanged` 时清掉续装记录（`.offline-pending` / `.offline-hold` / `.online-pending.json`）并恢复旧服务，否则 pending 留在 root 同级、删 root 也删不掉。I4 BuckyOSApp 读 `advice`，9 种语言加 `node_backup.problem.pre_release`。I6 macOS 旧 plist / 旧 node_daemon 路径、Windows 旧服务和旧注册表名 → 报错；`installer_min_version` 必须是 3，删 Protocol 分支。I7 文档。devkit 删 start_config 两处。§4.2 BuckyOSApp vault version < 2 → `VaultCorrupted` + 提示；macOS 钥匙串旧三分项当作不存在（登录缓存可重建）。pve-pack-system 的 package-kit 子模块手工同步同样 8 个文件。
- **P**：见 12.1 列的文档；另改了 `design/aicc/aicc_runtime_durable_data_schema.md`、`aicc_user_policy.md`（只接受 10），`design/opendan/protocol/` 三份（删 `session_readonly`），两份 AgentTool 文档（身份只来自 `agent.toml` 的 `[identity]`）。

### 12.3 替 owner 做的判断、要 owner 看的

1. F27：`agent.toml` 的 `[identity]` 这一级保留（Agent 包格式的一部分）。要不要也去掉？
2. AIWS `filter_annotation_ops` 用 `ctx.entity` 兜底：保留（它挡住批注 context 的脱敏），要不要删？
3. AIWS `ws.select_name` 和同名容忍：保留，现行 stable RPC、websdk CLI `aiws select-name` 都在用；要删得和 websdk 一起。
4. BuckyOSApp：vault 损坏时用同一句提示，要不要给 App 单独一句；7 种外语的新文案需要过目。
5. devkit `config_builder.py` / `perpare_installer.py` 整个模块没有入口引用，只删了 start_config 两处；要不要整删？
6. websdk `parseSystemOpen` 的旧深链接 `open=…&intent=preview`：按 Q8（外部输入）保留。
7. ext-fonts 1.0.0、ext-model-loader 1.0.0 的 release manifest 没有 `app_id`（build.py 不写），所以 `ext_tools_install.rs` 的 seed 包 `app_id` 回退保留；两个包重发带 `app_id` 后再删。
8. SN 的 `sn_device_info.rs` 有 DROP TABLE 式升级（D9 不改），需要告知 SN 维护者。
9. demo.buckyos.io 的 HomeStation 有 `cyfs://` 旧条目，ver0 上线前要重置（V5）。
10. F14 顺带让 `user.set_msg_tunnel` 拒绝 `user:` 前缀。
11. `buckyos-api/src/test_config.rs` 仍往 node_dir 写 `start_config.json`（测试夹具，没改）。
12. `security/<user>/key`（本地账户的 Ed25519 私钥）现在没有读取方。owner 12-06 答：**security 里的东西都不会删除**。保留写入，第二轮登记进 identity-config（能解析成 Ed25519 私钥）。
13. `AgentProfile`（owner 编辑的名片，三个字段都可选）没有加标记，也没加 deny。
14. 容器入口 `sync_tree.ts` 按 `AR/.sync/upstream.json` 同步一遍，Loader 再按 `.meta/rootfs_sync.json` 同步一遍，两套对“本地改过”各记一份。建议把 `.sync/*` 声明为可重建；入口这一套留不留由 owner 定。
15. msg-center 设置里的 `telegram_tunnel.bindings[]`、`gateway.session_dir` 只有手写配置在用（PRD B.8），按 Q8 保留。
16. nfs-server、homestation、msg-center 的设置每次 boot 都会写，缺 key 只可能来自开发期，但读取方仍按“缺 key 用默认值”处理。
17. 宽松读取保留：Lite 上 `native_agent_node` 读不懂时打 warn 并不放到宿主机；scheduler `executor_auth`、AIWS `auth` 读不懂 Agent 设置时当作未启用（拒绝放行）；`skills::package_files` 只取清单的 `files` 键；`tools/online/*.json` 的 `online_record()` 不比对 schema。
18. `owner_records/binding_graph`（`{hex64: hex64}`）没有结构体：第二轮只查形状，要不要声明为可重建由 owner 定（现在没有重建代码）。
19. 第一轮之后，开发期 Zone 上这些服务会拒绝启动：aiworkspace、nfs、homestation、msg-center 的设置没有标记，AICC 库是 10。这是预期行为（V5 本来就要重装）。

### 12.4 测试（第一轮）

- 各组自测：sqlite-schema、buckyos-api 550、kmsg、system_config、node_executor、task_manager、scheduler 140、node_daemon 323；aicc 1073、repo_service、homestation、local_models 60、control_panel 298；libopendan、llm_context 109、opendan 138、opendan web tsc + playwright 34；Desktop tsc、system-info-widget e2e 14/14、text_editor 25 + e2e 31、buckyos-agent deno 202、websdk jest 1714（1 条 `file_meta` 用本机样本，无关）；buckyos-base name-client / name-lib、cyfs-ndn fs_meta 136 / package-lib 39 / named_store 128；publish 76、pve 安装器各套、devkit 105、BuckyOSApp vitest 52。
- 整合（加上 buckyos-base 本地 patch 后）：`cargo check --workspace --tests` 0 错误；control_panel 298、msg_center 278（子任务报的 2 条 `test_group_remote` 失败在整合时通过）、node_daemon 323、node_updater 47 + 2 + 3、system_config 5 + 49、verify_hub 51 全过。负载低时重跑：`aiworkspace --test process` 6/6、`aiworkspace-store` 全过、cyfs-ndn `concurrent_writes` 4/4。
- msg_center `test_group_remote::cross_zone_accept_recovers_lost_response_and_first_sync_failure`（:764 `sync_pending`）时过时不过：在干净的 HEAD 工作树上只跑 `test_group_remote::` 同样 3 次挂 2 次，是原有的时序问题。`stale_invitation_cannot_erase_recovery_of_a_confirmed_invitation`（:942）在本树整包跑时挂过两次，只跑这一组时没挂过；HEAD 上只跑这一组 3 次都过，整包跑没在 HEAD 上对照，**未确认**与改动无关。
- 没跑的：agent_tool 的 4 条 grep 用例缺 `rg`；fs_daemon 缺 fuse3；macOS / Windows 安装器脚本（本机无 zsh / pwsh）；BuckyOSApp tauri `cargo test`（缺 libsoup-3.0）；node_updater 正式版二进制（本机构建号 `0+build…` 低于夹具）。

### 12.5 提交顺序与本机临时改动

- cyfs-ndn、buckyos-base 先提交推送 → buckyos 更新 `Cargo.lock` → 再定 `[audited_sources]`（B2）。websdk 先推，buckyos 侧再 `pnpm update`。publish 子模块提交后更新 pve-pack-system 的 package-kit 指针，再跑 `sync --check`。
- `src/.cargo/config.toml` 里 cyfs-gateway、cyfs-ndn、buckyos-base 的 path patch 只在本机，不提交。

### 12.6 R 组第一轮：写入方的准备（2026-12-06，未提交）

四个并行子任务按数据项分工，只改写入方、读取方和结构体（node_updater 的 reader 在第二轮）。

- **服务设置**：`services/{aiworkspace,nfs-server,homestation,msg-center,gateway}/settings` 加 `schema`（`buckyos.<服务>.settings.v1`）和 `deny_unknown_fields`，通用解码 `completed_install::decode_marked_json`；msg-center 的设置结构体挪进 buckyos-api；删了重复的 `buckyos-api/src/zone_gateway.rs`。scheduler boot 写带标记的值，boot 模板里自带的设置必须能解析，否则 boot 失败。读取方：缺 key 时 gateway、aiworkspace 报错（boot 一定会写），nfs-server、homestation、msg-center 用默认值；读不懂一律报错。`nodes/*/model_runtime/settings`（`buckyos.model_runtime.settings/1`）、`services/local-models/settings`（加 `parse` 和 deny）同样处理。
- **ext tools**：`system/ext_tools/desired/<id>` 加 `buckyos.ext_tools.desired/1`；`tools/versions/*/*.json`（`VersionSidecar`，`buckyos.ext_tools.version/1`）改为公开并按标记检查；node_daemon 启动时按回执重写 `tools/current.json`（只管本机 root，容器卷 root 没做）。
- **OpenDAN / Agent**：`.meta/identity.json`（`opendan.root_identity/1`）和 `.meta/rootfs_sync.json` 的结构体挪进 `libopendan::agent_root`。**认领 AgentRoot 时文件损坏或格式不对改为报错，不再把整个 AgentRoot 归档走**；只有记录明确属于另一个 Agent 才归档（PRD 已改）。`users/*/agents/*/settings` 加 `schema_version: 1` 和 deny，所有读取方改用 `AgentSettings::decode`；`MainAgentChoice`、`AgentNameReservation`、`AgentExecutorRecord` 挪进 buckyos-api；`system/agent_slot` 读不懂报错；会话 `transfers/<id>.json` 读不懂就丢弃。
- **control_panel / scheduler / SSO**：调度快照、`app_mutations` 的租约读不懂就丢弃重建；`system/product` 由 control-panel 每次启动重写，读不懂时 scheduler 跳过本轮（不再按 full 处理）；在途安装记录、removal 请求读不懂报错。SSO 和分享的私有结构体挪进 buckyos-api。`StagingQuota`、`validate_zone_owner_user_id`、`decode_user_group` 等校验函数。`boot/config` 是跨进程协议（经 `BUCKYOS_ZONE_CONFIG` 传给所有服务和 App），按 Q7 不加字段。
- **Q6 删除**：`services/verify-hub/settings`、`services/repo-service/settings`、`services/repo-service/pkg_list`、`system/system_pkgs` 的写入（四个仓库都没有读取方）。`security/<user>/key` 按 owner 答复保留。
- **nfs-server**：filedb `kv` 的 `mounts` 改成 `{schema: "buckyos.nfs_server.mounts.v1", mounts}`（结构体挪进 `buckyos-api::nfs_filedb`）；`handle_key` 加 32 字节检查，`acl_defaults_seeded` 值必须是 `"1"`。
- **AICC**：导出 `validate_persisted_json`、`validate_local_metadata_dir`、`STORAGE_SCHEMA_VERSION`；按 Q6 删了只写不读的 `aicc_credit_charge.pricing_json`、`aicc_quota_counter.scope_json`，**库版本 10 → 11**（只删列不升版本的话，旧库第一次计费会撞 NOT NULL）。设计文档已改。
- **owner 资源**：`ResourceBinding`、`ObjectAliasRecord`、`OwnerOperation`、`OwnerShareRecord` 在 buckyos-api 定义（`schema_version: 1` + deny），`owner.rs` 改用它们；`object_aliases`、`owner_shares` 的存储值新增 `schema_version`，API 输出不变。
- **节点身份**：`load_local_device_config_for_roots`、`load_zone_document_override` 等按 root 读取、严格校验的函数，给第二轮的 node-daemon reader 用。

替 owner 做的判断、待定的事见 12.3 第 13–19 条。

### 12.7 R 组第二轮与验收（2026-12-06，未提交）

**第二轮（node_updater）**：两个并行子任务。
- system-config 里的 key：kernel-config、application-config、service-settings、identity-config、sso-config、config-feed 扩了 areas。新建 agent-config、owner-resources 两个 reader。`security/*/key` 登记成能解析的 Ed25519 私钥。
- 节点文件和数据库：
  - node-daemon 校验节点身份。owner 签名的 Device / Zone 文档要验签，设备私钥沿身份找到，TLS 证书校验 metadata 和 keyref。
  - tool-receipts 加了 `versions/`、`online/`；`journal.json` 存在时报 `migration_failed`，提示先启动一次 BuckyOS。
  - aicc 改用 `aicc::STORAGE_SCHEMA_VERSION`（11），JSON 列逐行校验。
  - nfs-metadata 校验 `kv` 四行。
  - agent-storage 加了 AgentRoot 的归属、模板同步、runtimes、workspaces、perception、Goal 作业、TodoList。
  - rdb reader 改用 `parse_spec_rdb_instances`（buckyos-api 里改成 `pub`）。
  - `backup/scope.rs` 不再备份 `local/model_runtime`、`finder_cache.json`、`data/.fsdb/archive`、`oauth.sqlite`，设计文档已同步。
  - `[review].conclusion` 列出了已登记的范围、声明为可重建的清单、写不进 areas 的、不登记的，以及还没登记的（AIWS 的 `trash/`、`.opendan-workspace.json`；AgentRoot 的 `state/artifacts/`、`deliveries.jsonl`、`browser/visits.json`、`sync/<task>/task.json`、`runtime_ops/`、`sessions/.ids/`；spider 桶）。
- 主会话的取舍：AgentRoot 的 `.meta/identity.json` 指向另一个 Agent 时，reader **不拒绝**（Loader 认领时会把旧根归档，这是现行版本能处理的状态），只校验格式。
- 要 owner 看的：
  - 下列结构体没有 `deny_unknown_fields`，多出来的字段拒不掉：`AgentProfile`、`ZoneConfig`、`NodeConfig`、SSO 各记录。
  - `PolicyBody`、`StoredSources`、`AppLoginSettings` 的字段全有默认值，JSON `[]` 也能解析成功。
  - Device / Zone 文档 JWT 的 `exp` 是激活时的 5 年，过期后 migrate 判 unsupported，与 node_daemon 启动时一致。
  - SKIPPED 没加的候选：AIWS `runs`、`.fsdb/staging`、`copy-locks`、`ndm_uploads`、`llm_map`。
- 测试：node_updater 61 + 2 + 3 全过（含新增的 CI 构建号解析用例）；`test_audit_node_readers.py` 通过。`audit-node-readers.py` 提示 cyfs-gateway 自 d05b7af 有 1 个提交（`f17e06e4`，只改 `AGENTS.md`）。

**V3（2026-12-06，VM 301 alice 的开发期数据拷贝）**：用本树的静态构建，`VERSION=0.7.0` 模拟正式版的构建号，对 `/root/v3-ver0/root`（570 个文件）跑 migrate 和 export。
- 两者都返回 `unsupported_schema`，`module = kernel-config`，`area = system/buckyos_info`，`recovery = unchanged`，`advice = uninstall_pre_release`，stderr 是 Q3 的提示句。来源构建 `0.7.0+build261105.main.e6a07ed77176`。export 的目标目录是空的。
- 数据区逐文件摘要不变，只多了 node_updater 自己的空锁文件 `.node-updater/lock`。
- 试跑时发现并修了一处：CI 构建号形如 `261105.main.<sha>`，原来整串解析失败、当成 0。现在取开头的数字，新增用例 `a_ci_build_number_is_compared_by_its_date`。
- 开发构建（版本 `0+build…`）跑同样的数据会得到 `upgrade_buckyos`，因为 `0 < 0.7.0`。这只是开发构建版本号的问题，正式版不会出现，但用开发构建做验收时要注意。
- 没做：安装器层面（覆盖安装、显示提示句、旧服务重新启动）；单项校验（AICC 标记 5、`library.sqlite` 版本 1、`node_identity` v1 时 node_daemon 退出），这些被 U8 先挡住，只由单测覆盖。
