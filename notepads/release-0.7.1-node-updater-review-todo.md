# 0.7.1 发版前 Node Updater 复核 TODO

2026-12-17 立项，同日实施完代码部分并提交（记录见 §8）。按《Node Updater 设计》§5 对 ver0 → main 做了一遍只读复核，这里是结论和待办。owner 同日答复了 §4 的三个问题。还没做的：P1-2 真实数据验证。

核对基线：buckyos `da6f28f7d`，行号都是这个提交上的。ver0 是 tag `beta2.2-ver0`（buckyos `ae3307d7e`）。依赖仓库：cyfs-gateway `8676f65a`、buckyos-base `1767664`、cyfs-ndn `00817b5`。

**动手前先看工作区。** 立项时另一个会话正在改 `src/kernel/node_updater` 下的 `readers/sql.rs`、`readers/tests.rs`、`readers.toml`（#879，未提交）。

相关文档：`release-0.7.1-version-bump-todo.md`（升版本号，§4 的安装验证还空着）、`product/buckyos_desktop_installer/Node Updater 设计.md`。

## 1. 复核结论

ver0 以来，34 个 reader 里有 4 个的 `schema` 变了，另有 1 处只变了值。转换代码都已写好并有测试，缺的是 aiworkspace 的备份恢复入口。

| 数据 | ver0 → 现在 | 提交 | 覆盖安装 | 恢复 ver0 备份 |
| --- | --- | --- | --- | --- |
| `services/aiworkspace/settings` | v1 → v2 | `ae5bd036c` | 有 | 有 |
| `system/install_settings` 的 PIKG 路径 | 值变了，格式没变 | `d458f6894` | 有 | 有 |
| msg-center 库 | 13 → 14 | `ad7ddba9b` | 有 | 有 |
| AICC 用量库 | 11 → 12 | `f27657590` | 有 | 有 |
| 工作区文档 | 1.0 → 1.4 | `684a3be0d`、`b3ec84923`、`99b28f1b0` | 有 | **没有，见 P0** |

工作区文档的转换会把公式单元格变空。这是 1.4 的设计，用户看得见，发布说明里要写。

三个依赖仓库自 ver0 以来没有改已登记的格式。ver0 用的提交是按时间推的（buckyos-base `15d3ec5`、cyfs-ndn `edc84ba`），本机没有 ver0 的 `release.json` 可对。

## 2. P0：恢复 ver0 的备份被拒

### 现象

在 0.7.0 上导出的备份，拿到 0.7.1 上 `inspect` 或 `import`，返回 `unsupported_schema`，模块是 `aiworkspace`，理由是“备份由预发布版生成”。换机器、重装系统后恢复都走这条路。

### 原因

`backup/inspect.rs:134-165` 的 `modules()` 把备份清单里每个 reader 的 `schema` 串和本机的逐字比较。不相等时，只有三个 reader 有“可以转换”的分支（149–158 行）：service-settings、aicc、msg-center。aiworkspace 的串也变了，但没有分支，落到最后一支成为 `unsupported`，`inspect.rs:337` 据此拒绝整个恢复。

```
ver0： format 1.0, doc 7, local 1, library 2, users 1, sessions 1
现在： format 1.4 (from 1.0, 1.1, 1.2; formula cells become empty; includes …), doc 7, local 1, library 2, users 1, sessions 1
```

现有四个恢复测试每个只改清单里的一项，所以测不到。真实的 ver0 备份里四项同时是旧的。

### 要做的

- [x] **P0-1 加 aiworkspace 的恢复分支。**
  - `readers/mod.rs:19-21` 旁边加一个常量，值是上面 ver0 的整串。
  - `inspect.rs` 的 `modules()` 加一支：`id == "aiworkspace"` 且清单里的串等于这个常量时返回 `convert`。
  - 只认 ver0 的串。1.1、1.2 从未发布，不给恢复入口。
- [x] **P0-2 恢复 1.0 工作区的测试**（`backup/tests.rs`，照 `message_store_13_backup_is_migrated_on_restore` 的写法）。
  - 备份里放一个 1.0 的工作区，表格里有一个公式单元格和一个普通单元格。夹具可以借 `readers/tests.rs:700` 那个用例的。
  - 清单的 aiworkspace 改成 ver0 的串，`build` 改成 `0+build261207`。
  - `inspect` 成功，aiworkspace 的动作是 `convert`。
  - `import` 到空节点后：`format_version` 是 1.4，公式单元格为空，普通单元格、`library.sqlite`、`users.sqlite`、`sessions.sqlite` 不变。
  - 清单改成一个不认识的串（比如 `format 0.9, …`），仍然返回 `unsupported_schema`。
  - 如果恢复后文档还是 1.0，说明 `import` 没有应用 reader 暂存的工作区副本，要一起修。这条路径以前没有被走到过。
- [x] **P0-3 用整份 ver0 清单做测试。** 这条用来防止同样的问题再出现。
  - 把 ver0 的 34 个 schema 串存成夹具 `src/kernel/node_updater/tests/released/ver0-schemas.json`，从 tag 生成，不手写：
    ```bash
    git show beta2.2-ver0:src/kernel/node_updater/readers.toml | python3 -c "
    import sys, tomllib, json
    readers = tomllib.loads(sys.stdin.read())['reader']
    print(json.dumps({r['id']: r['schema'] for r in readers}, ensure_ascii=False, indent=1))"
    ```
  - 测试一：清单的 `schemas` 整个换成夹具，`modules()` 的结果里没有 `unsupported`，`convert` 恰好是 service-settings、msg-center、aicc、aiworkspace 四个。
  - 测试二：一份备份里同时放五处旧数据（工作区设置 v1、三条旧 PIKG 路径、msg-center 13、aicc 11、1.0 工作区），`import` 成功，五处都转换。system-config 的两处要合成一次写入，否则会以 “overlapping migration destinations” 失败。
  - 以后每发一个正式版，往 `released/` 加一份该版本的夹具，测试对目录里的每一份都跑。谁改了 `schema` 串却没加恢复分支，这个测试会失败。
- [x] **P0-4 打 ver1 的 tag 之前把 schema 串定稿。**
  - `schema` 串会写进每一份 0.7.1 备份的清单，恢复时逐字比较。现在 aicc 是 `12 (from 11)`，aiworkspace 带一长段说明。0.7.1 发出去之后，谁改一下措辞，所有 0.7.1 的备份都会被拒，和这次是同一个问题。
  - 改成只写版本：aicc 为 `12`，aiworkspace 为 `format 1.4, doc 7, local 1, library 2, users 1, sessions 1`。“从哪个版本转换”“1.4 包含什么”挪到该 reader 上方的注释里。
  - 这两个串还没发布过，现在改不影响任何已有备份。
- [x] **P0-5 更新《Node Updater 设计》§5。**
  - 第 2 步补一句：`schema` 变了的 reader，除了转换代码，还要在 `modules()` 里加恢复分支，并通过 `released/` 的测试。
  - 字段表里写明：`schema` 只写版本，不写说明，因为它是备份恢复的比较键。

### 验证

- [x] `cargo test -p node_updater -- --test-threads=1`。并行跑会偶发 “could not acquire lock”，不是这次改动引起的。
- [ ] 真实的 ver0 备份恢复到 0.7.1，见 P1-2。

## 3. P1：发布前还要完成的

- [x] **P1-1 #879：装了带数据库声明的第三方应用，覆盖安装被拒。**
  - 应用的 spec 里声明了 `rdb_instances` 且库文件已存在时，`readers/sql.rs` 的 `discover` 返回 `no data reader`，`migrate` 给出 `unsupported_schema`。ver0 的 node_updater 就是这样。
  - 另一个会话在改，立项时未提交。合入后确认三件事：声明了且库已存在时迁移通过、原文件不变；库损坏时报出应用和实例；完整备份里有这个库。
- [ ] **P1-2 真实数据验证。**
  - `release-0.7.1-version-bump-todo.md` §4 的四项：全新安装、各平台 ver0 → 0.7.1 覆盖安装、Lite、同版本重装。
  - 用 0.7.0+build261208 的正式包装一个 Zone，准备好这些数据再升级：
    - 带公式单元格的工作区表格。
    - 加入过的群，有聊天记录。
    - 有绑定记录的 AICC 用量。
    - 有会话和 TodoList 的 Agent，跑过带子调用的任务。
    - 一个声明了 `rdb_instances` 的第三方应用（依赖 P1-1）。
  - 在 ver0 上导出一份完整备份，恢复到一台全新的 0.7.1 节点（依赖 P0）。
  - msg-center 升到 14 是在上次拿本机数据跑 `migrate` 之后，要重跑。
- [x] **P1-3 更新 `readers.toml` 的 `[review]` 和 `[audited_sources]`。** §5 要求无论有没有改动都更新。
  - `commit` 填这次复核覆盖到的 buckyos 提交（完整 SHA），`date` 和 `changed` 填当天。
  - `[audited_sources]`：buckyos-base `1767664250b4070e96e9c4f01c486449f6a1ee9c`、cyfs-ndn `00817b5e1992bccbabff75a4eb84d1f79d2e319e`、cyfs-gateway `8676f65afa29226835aad8b7963494cc455038f7`。发布包用的提交更新了就跟着改。
  - `conclusion` 写明 §1 的五处变化、§4 三项裁决的结果，以及 §5 那些“结构变了但没升版本”的项。
- [x] **P1-4 补登记。**
  - 新的 system-config 键：
    - `resolver/cache/<did>/<doc_type>/{doc,state,metadata}`。群 DID 那部分 ver0 就在写（`msg_center/src/group_publication.rs:29`），App DID 是 `23a5d77f8` 新加的（`control_panel/src/app_did_publication.rs`）。丢了之后别的 Zone 解析不到这个 App，要等人重新发布，所以不能算可重建。格式说明在 `sys_config_service/src/zone_did_resolver.rs:36-38`，`state` 没有版本标记。
    - `users/*/invoke/*` 和 `system/invoke/*`（`control_panel/src/invoke.rs:50-52`）。带 `schema_version: 1`，现在只有读取点，还没有代码写它。趁现在登记。
  - `audit` 列表补三个源文件，它们定义了已登记数据里的字段，现在审计脚本看不到：
    - `kernel/buckyos-api/src/app_doc.rs`
    - `kernel/buckyos-api/src/content_handler.rs`
    - `frame/msg_center/src/group_sync.rs`
  - ver0 时判为“要登记、还没登记”的几项仍然欠着（工作区的 `trash/` 已归到 §4 的 Q3）：工作区目录里的 `.opendan-workspace.json`；AgentRoot 的 `state/artifacts/`、`state/deliveries.jsonl`、`state/browser/visits.json`、`sync/<task>/task.json`、`runtime_ops/`、`state/sessions/.ids/`；spider 桶。定义它们的源文件自 ver0 没有动过，这次不挡发布。但登记之前，它们改了格式不会被发现。

## 4. 已裁决的三项（owner 12-17）

Q1 和 Q3 的转换要随 0.7.1 一起发布，和 P1 同样在发布前完成。

**Q1 删掉的 `baseline` 字段要不要由 node_updater 转换？**

> owner 12-17：按建议。system-config 的由 reader 去掉字段并删掉代码里的只读字段；AgentRoot 的不转换，记为例外。

背景：`ba8842760` 去掉了运行时基线检查。旧数据里的字段还在，服务读到后忽略，没有升版本，也没有经过 node_updater。

- [x] **Q1-1 reader 去掉 system-config 里的 `baseline`。**
  - `nodes/*/settings`：`executor.owner_agents.baseline` 和 `executor.profiles.*.baseline`。现在 `readers/config.rs:190-191` 只校验。
  - `services/control_panel/agent_executors/*`：`device.profiles.*.baseline`。现在 `readers/agent_config.rs:56-57` 只校验。
  - 字段不存在时不产生改动，重跑没有新的转换。
  - 这两处和工作区设置、PIKG 路径改的是同一个 system-config 库，要并进同一次写入，否则迁移以 “overlapping migration destinations” 失败。
  - `schema` 串不改：这两类数据没有版本标记，和 PIKG 路径的做法一样。恢复 ver0 备份时也走同一段转换。
- [x] **Q1-2 删掉代码里的只读字段。** `ExecutorProfile.baseline`（`buckyos-api/src/node_executor.rs:192`）和 `OwnerAgentsPolicy.baseline`（`:332`）。这两个结构拒绝未知字段，删掉之后没转换过的数据会报错，所以必须和 Q1-1 同一个提交。
  - `control_panel/src/agent_runtimes.rs:579-587` 丢弃请求参数里的 `baseline`，那是旧客户端的输入，保留。
  - `agent_mgr.rs` 里“旧版本设备记录”的用例改成 reader 的用例。
- [x] **Q1-3 测试。**
  - ver0 的 `nodes/*/settings` 和设备记录带 `baseline`，迁移后没有这个字段，其余不变；再跑一次没有改动。
  - 和工作区设置 v1、旧 PIKG 路径同时出现时，一次迁移全部生效。
  - 从 ver0 备份恢复后也没有这个字段。并进 P0-3 的测试二。
- [x] **Q1-4 AgentRoot 的记为例外**，写进 `[review].conclusion`：运行时记录的 `caps.baseline`、`baseline_check`、`tools_check`，会话配置里冻结的 `runtime.requirement.tools`、`runtime.frozen.caps.baseline*`、`cmd_skills[].missing_commands`，TodoList 的 `attempts[].baseline`。服务读到后忽略，node_updater 不改写。

**Q2 `jump` 成了保留应用名，升级时要不要检查？**

> owner 12-17：不用检查。之前能装 App 的都是开发者。

不改代码。写进 `[review].conclusion`：`22bd6a9b3` 起 `jump` 是保留名，reader 校验 `system/app_registry` 时不查保留名单（`readers/config.rs:96-98`）；ver0 的 Zone 如果有叫 `jump` 的应用，升级后 scheduler 的校验会失败，要先卸载它。

**Q3 回收站里的 1.0 工作区怎么处理？**

> owner 12-17：回收站里的也处理，当成不同分类来看。

这里把“不同分类”理解为：回收站单独登记成一类数据，不并进在用工作区的 area。理解错了就改 Q3-1。

回收站 `data/aiworkspace/trash/` 里有两种目录，都是完整的工作区文件夹（`doc.sqlite` 加 `local.sqlite`）：

- `<工作区 id>-<毫秒时间戳>/`：`ws.delete` 移进来的（`aiworkspace/store/src/service.rs:504-508`），保留 30 天。
- `restore_<id>/`：恢复覆盖一个工作区时换下来的旧副本（`service.rs:641-643`），按修改时间保留 30 天。

不转换的后果：到期清理时，服务要先打开这个文件夹，释放它占着的对象，再删掉它（`service.rs:161-200`）。打开只接受当前格式（`workspace.rs:599-607`）。1.0 的文件夹打不开，只记一条错误日志，文件夹照删，对象不释放，这部分空间之后不会被回收。

- [x] **Q3-1 登记。** `readers.toml` 加一个 reader 条目 `aiworkspace-trash`，area 是 `file/data/aiworkspace/trash/*`，`schema` 写 `format 1.4, doc 7, local 1`，`audit` 列 `frame/aiworkspace/store/src/service.rs` 和工作区 reader 用的那几个格式源文件。把 `[review].conclusion` 里“还没登记”的 `trash/` 去掉。
- [x] **Q3-2 转换。** 复用在用工作区的那段（`readers/sql.rs:958` 附近）：1.0 改成 1.4，公式单元格置空，再做存储校验。两种目录都处理。
  - 目录名不是 `ws_` 开头，不能照搬 `workspaces/` 的遍历条件。
  - 读不了的文件夹和在用的工作区一样报错，不跳过。想放宽成“损坏的回收站条目只警告”的话改这一条。
- [x] **Q3-3 测试。**
  - 回收站里放两种目录各一个 1.0 的，迁移后都是 1.4，公式单元格为空。
  - 已经是 1.4 的不产生改动。
  - store 的用例：转换后的文件夹到期清理时能释放对象。
  - ver0 备份里的回收站恢复后也是 1.4。ver0 的清单里没有 `aiworkspace-trash` 这一项，`modules()` 只看清单里有的，不影响 P0-3。
- [x] **Q3-4 导出范围。** 确认 `data/aiworkspace/trash` 在完整备份里（`backup/scope.rs` 按顶层目录划，应当在，实施时核对）。

## 5. 记录即可，不用改代码

这些都是 ver0 的数据在 0.7.1 上读得出的变化，写进 `[review].conclusion`：

- reader 同时接受 1.1、1.2 的工作区文档。它们从未发布，按规则不必接受，留着是为了开发环境的 Zone，没有害处。
- 1.4 之后加进工作区的内容（便签墙、订单、明信片、足迹、模板数据、画布参数）都在未发布的 1.4 里，对 ver0 不需要转换。
- `local_meta` 新增 `upload_key`、`pending_footprint/*`；`user_state` 新增会过期的 `@map-locations:*`。
- msg-center 的 `JoinedGroupState` 加了可选的 `unverified`（`f8f9362ad`）；`NotifySource` 加了 4 个可选字段（`7b8187d83`）；`msg_idempotency` 多了操作域 `app_send_v1`。
- AppDoc 加了可选的 `window.mobile_browser_open` 和 `content_handlers[].intents.share`。
- task-manager 的内置 schema `download/v1` 到版本 3，是启动时补的种子行，库版本 8 不变。
- nfs 的 `shares` 表出现 `source_path` 为 `repo:*` 的货架链接，评分写进 `meta_records`，DDL 不变。
- worklog 的 Outcome 加了可选的 `call_id`，新增 kind `process_ended`。
- #828 之前留下的悬空子调用帧，由服务打开会话时自己收掉（`lib_opendan/src/runner/reconcile.rs:35-56`）。这是修中断留下的运行状态，不是格式转换。
- 升级后的 Zone 里，`services/msg-center/spec` 的 `rdb_instances` 版本仍写着 13。打开数据库用的是编译进去的常量，没有发现读这个字段做比较的地方。

## 6. 不属于 node_updater，发布前一起处理

- [x] main 把 `src/publish` 钉在 `54f9634`，这个提交没有推送（#838）。安装器仓库远端 main 是 `8495413`，含 Windows 保活任务的修复。重新钉到远端有的提交。
  - 12-17：`54f9634` 只改了 `tests/test_make_local_pkg.py` 的 3 行（对应 buckyos `make_local_pkg.py` 用 `buckyos-build.py` 的写法），只钉 `8495413` 这个测试会失败。owner 同意后把它 cherry-pick 到 `8495413` 上推到安装器仓库 main，是 `5d24dbc`，安装器的 74 个测试都过，main 改钉到 `5d24dbc`。
- [x] cyfs-gateway 的 SN 端新增了重设密码和 BNS 历史查询的接口。发布前确认 SN 服务已经部署了这些改动（复核时没有查）。
  - 12-17 查过：`sn.buckyos.ai/kapi/sn/auth` 的 `auth.owner_login` 返回参数错误（不认识的方法返回 `Unknown method`），`bns.buckyos.ai/kapi/bns` 的 `document.get_version` 正常应答。两个都已部署。

## 7. 复核时没有核实的

- 工作区各实体类型的负载校验（`types.rs`、`filter.rs`、`value.rs`，约 1400 行改动）只看了删除行和键名，判断为只增不减，没有拿 1.0 的数据逐类型验证。P1-2 的真实数据验证会覆盖到。
- local-models 的订阅状态目录没有读，只确认了 AICC 的。

## 8. 实施记录（12-17）

代码部分在 buckyos main 上实施，和 `src/publish` 的重钉分成两个提交，都没推送。基线是 `58fe9b5db`（比立项时的 `da6f28f7d` 多了 #880 的 `bd037c156` 和 README 的 `8b112f5e9`，两者都没改已登记的格式）。

**P0**

- `readers/mod.rs` 加 `AIWORKSPACE_VER0`，`backup/inspect.rs` 的 `modules()` 加 aiworkspace 的分支。
- `readers.toml`：aicc 的 `schema` 改成 `12`，aiworkspace 改成 `format 1.4, doc 7, local 1, library 2, users 1, sessions 1`。说明挪进各 reader 上方的注释，msg-center、service-settings 也补了同样的注释。
- 夹具 `tests/released/ver0-schemas.json` 按 P0-3 的命令从 tag 生成，34 项。
- `backup/tests.rs` 新增三个用例：
  - `ver0_workspace_backup_is_migrated_on_restore`（P0-2）。`import` 本来就会应用 reader 暂存的工作区副本，不用改。
  - `every_released_manifest_is_restorable`（P0-3 测试一）。对 `tests/released/` 下每一份夹具检查：`schema` 和本机不同的 reader 都是 `convert`，相同的都是 `same`。ver0 那份另外检查 `convert` 恰好是四项。
  - `a_ver0_backup_with_every_old_format_is_restored_in_one_import`（P0-3 测试二）。一份备份里同时放工作区设置 v1、ver0 的 PIKG 路径、msg-center 13、aicc 11、在用和回收站里的 1.0 工作区、带 `baseline` 的三类执行器记录，清单换成整份 ver0 夹具，一次 `import` 全部转换。
- 《Node Updater 设计》§5：规则里加“在 `modules()` 加恢复分支”，第 2 步写明恢复分支和 `tests/released/` 夹具，字段表加 `[[reader]].schema`。

**Q1**

- 和 TODO 的出入：ver0 的 `nodes/*/config` 也有 `baseline`。scheduler 从 settings 派生 `executor.profiles` 时把它带了过去（ver0 的 `profile_for` 复制 `baseline`）。不转换的话 0.7.1 的 scheduler 读不出当前配置，会把 `generation` 从 1 重新算。所以 reader 去掉三处：`nodes/*/settings` 的 `executor.profiles.*.baseline` 和 `executor.owner_agents.baseline`、`nodes/*/config` 的 `executor.profiles.*.baseline`、`services/control_panel/agent_executors/*` 的 `device.profiles.*.baseline`。
- 做法：`readers/config.rs` 的 `without_baseline` 先去掉字段再按结构解码，有改动的走 `rewrite`，和 PIKG 路径、工作区设置共用一份暂存的 system-config，一次写入。
- 删掉 `ExecutorProfile.baseline`、`OwnerAgentsPolicy.baseline`，以及 19 处 `baseline: None`。`ExecutorRuntimeInfo.baseline` 是旧执行器报上来的协议字段，保留。
- 和 TODO 的出入：`agent_runtimes.rs` 只留丢弃请求参数 `baseline` 的那段（旧客户端的输入）。原来的 `policy.remove("baseline")` 删的是已存数据里的字段，现在数据由 reader 转换，一并删了，测试改成只在请求里带 `baseline`。`agent_mgr.rs` 里“旧版本设备记录”的用例去掉了 `baseline`，旧记录由 reader 的用例覆盖。
- 测试：`ver0_executor_baselines_are_dropped_with_the_other_system_config_changes_once`。三类记录带 `baseline` 时，本版本的结构都拒绝；迁移后没有这个字段、其余不变；和 PIKG 路径、工作区设置 v1 同时出现时只有一次写入；再跑一次没有改动。备份恢复见 P0-3 测试二。
- Q1-4 的例外和 Q2 写进了 `[review].conclusion`。

**Q3**

- 新 reader `aiworkspace-trash`（`sql::trash`），area `file/data/aiworkspace/trash/*`。在用工作区和回收站共用 `workspace_folder`。
- 和 TODO 的出入：哪些目录算回收站条目，由 aiworkspace 自己定义。`aiworkspace-store` 新增公开的 `trash_entry`，`sweep` 和 reader 都用它，规则只有一份。`<id>-<毫秒>` 会核对文档里的工作区 id，`restore_<随机>` 不核对。名字不属于这两种的目录永远不会到期，aiworkspace 不会打开它，reader 也跳过。
- 测试：
  - `trash_holds_workspaces_of_its_own_category_converted_like_the_ones_in_use`：两种目录都转换，公式单元格为空，1.4 的不再改；id 不符、缺 `local.sqlite` 都报错。
  - `a_converted_trash_folder_releases_its_objects_when_it_expires`：真实的 aiworkspace `Service`。删除后把文档改成 1.0，经 reader 转换并 apply，30 天后 `sweep` 删掉文件夹并释放对象。放在 node_updater 里，因为它要跑 reader。
- Q3-4：`data/aiworkspace/trash` 在 `scope.rs` 的 `data` 下，不在 `SKIPPED` 里。P0-3 测试二恢复出了回收站里的工作区。

**P1**

- P1-1：#879 已随 `bd037c156` 提交。三件事都有测试：
  - 库已存在时迁移通过、原文件不变：`app_rdb_prepare_leaves_creation_and_business_schema_to_the_app`。
  - 库损坏：原来只报路径，现在 reason 里写出应用、所属用户和实例（`App rdblab.alice.bns.did of alice, instance games`）。
  - 完整备份里有这个库：`backup_contract.rs` 的 `managed_app_rdb_survives_migration_and_restore_with_an_uncheckpointed_wal`。
- P1-3：`[review].commit` 是 `58fe9b5db8a6e9c8100257353bbbbee51f702f71`，`date`、`changed` 都是 2026-12-17。`[audited_sources]` 按 TODO 填。conclusion 重写成本次复核的结论，ver0 那次的“声明为可重建”“写不进 areas”“不登记”三段照旧保留。依赖仓库从 ver0 的提交（buckyos-base `15d3ec5`、cyfs-ndn `edc84ba`、cyfs-gateway `f17e06e4`）到记录的提交，审计脚本没有报已登记的文件。
  - conclusion 里多写了一条：config-feed 的 areas 在 `b49f56b93` 扩到整个 `config_feed` 目录（按兼容版本分目录，基础版本的目录名不变），`schema` 不变。
- P1-4：
  - 新 reader `resolver-cache`（`identity_config::resolver_cache`）。照 resolver 读的方式校验：`document_status` 的取值、active 要带文档（`did` 槽位指向其他类型的除外）、migrated 要有 `migration_target`、两个 DID 字段、active 文档要有 `iat` 或 `exp`。`doc` 必须是 EncodedDocument，`metadata` 不校验。
  - 新 reader `invoke-handlers`（`config::invoke_handlers`）。为此把 control-panel 里的 `Handler` 挪到 `buckyos-api` 的 `content_handler.rs`，叫 `InvokeHandler`，两边用同一个 `parse`。
  - 两类都是新 reader，不改已有 reader 的 `schema` 串，免得 ver0 的备份因此恢复不了。
  - application-config 的 audit 补 `app_doc.rs`、`content_handler.rs`，msg-center 的 audit 补 `group_sync.rs`。
  - ver0 时欠下的几项仍没登记，写在 conclusion 末尾。

**测试**

- `cargo test -p node_updater -- --test-threads=1`：87 个全过。
- buckyos-api 的 node_executor、content_handler：12 个过。control-panel 的 agent_mgr、agent_runtimes、invoke、agent_daemon：36 个过，1 个本来就 ignored。scheduler 的 executor：24 个过。
- node_daemon 的 host_account、node_executor：6 个过。node_executor、buckyos_agent_daemon 的测试和 computer_driver 的 examples 编译通过（改了 `baseline: None` 的地方）。
- aiworkspace-store 全部：244 个过，7 个本来就 ignored。跳过了 `staged.rs` 的 `a_commit_over_one_request_undoes_redoes_and_reaches_a_replica`：debug 构建下 10 MiB 的提交来回撤销，跑了 10 分钟没结束，我把它停了。它不调 `sweep`，碰不到这次改的代码。
- 没有拿真实 Zone 的数据跑，见 P1-2。
