# 数据源包：定义稿

状态：定义稿，2026-12-01。owner 定放到下一轮实现（Q14），这一轮只出定义。登记表里的位置见 [PIKG 类型登记表](../types.md) §1、§11。本文写的东西现在都不存在，实现时以这里为起点，按 [§6 的门槛](../types.md#6-新增类型的门槛) 补齐。

## 1. 现在的数据源是什么

数据源现在不是包，是工作区里数据实体（表、rich text、记录、素材、目录）的 `source` 属性（aiworkspace README “Sources”，`core/src/types.rs` 的 `check_source`）：

- 网址或别的工作区的发布链接：Desktop 里“作为数据链接”，直接建出一个带 `source` 的数据实体并刷新。
- Zone 里的文件加同步任务（`kind: zone`，`sync: { agent_id, task_id }`）：由 Agent 建。它建表、写同步程序、`agent-session sync try` 试跑、`sync put` 登记；密钥只能由主人本人填。
- 同步程序是一段 Deno 脚本，放在 AgentRoot 的 `sync/<task_id>/`（`task.json`、`program.ts`、`state.json`、`runs.jsonl`、`out.json`），由 Agent 的宿主按 `schedule.every_secs` 运行。它只能访问 `hosts` 里声明的主机，没有文件、环境变量和子进程，120 秒、输出 32 MiB 以内（`lib_opendan/src/sync.rs`）。管理同步任务的是 Agent 的 `sync.*` kRPC（`sync.put`、`sync.try`、`sync.run`、`sync.set_secret`、`sync.set_enabled`、`sync.delete` 等）。
- 加、改、删一个实体的 `source` 只有工作区的 owner 能做；带 Source 的数据实体可以随模板走，但只有 owner 能引入。

## 2. 包里带什么

数据源包是 `app_type: aiws` 的包，清单 `aiws-manifest.json` 加一个新的内容列表 `data_sources`（清单只增不改，不破坏冻结）。每一项：

| 字段 | 内容 |
| --- | --- |
| `id` | 包内唯一，`[a-z0-9][a-z0-9-]{0,63}` |
| `title`、`description` | 给人看的 |
| `schema` | 表结构：`schema_id`（`<namespace>.<name>@<major>`，`buckyos.` 保留给系统）和字段（`field_id`、类型、是否必填），以及 `def`：`meaning`、`primary_key`（1–4 个字段）、`freshness`、`limit` |
| `source` | Source 定义，形状同实体的 `source` 键，去掉落地时才知道的东西（`agent_id`、`path`）：`kind`（`url` 或 `zone`）、`url?`、`mode`、`refresh?`、`auth_mode`、`query?` |
| `sync`（可选） | 同步程序：`program`（包内文件 `data_sources/<id>/program.ts`）、`hosts`（声明的主机）、`schedule`（`every_secs`）、`inputs` 的缺省值、`secrets`（只有名字，不带值） |

`kind: url` 的数据源不带同步程序，由 aiworkspace 服务自己取。`kind: zone` 的数据源必须带同步程序：它写 `out.json`，表读这个文件。

## 3. 落到哪里

落地跨两个服务：

1. **库**：和控件、模板一样，包先装进用户的库（aiworkspace `ext.install`），不建任何工作区里的东西。
2. **工作区**：用户在一个工作区里“添加数据源”（像 `ext.import` 引入控件）。这一步建表（带 `schema_id` 和 `source.def`），写 Source。只有这个工作区的 owner 能做（设置 Source 是 owner 的事）。
3. **Agent**：带同步程序的数据源同时在一个 Agent 上建同步任务（`sync.put`，程序、主机、时间表、密钥名来自包），然后把表的 `source.sync` 指向它（`agent_id`、`task_id`，`path` 是 `/home/<owner>/agents/<agent_id>/sync/<task_id>/out.json`）。这个 Agent 必须是工作区 owner 的 Agent。

## 4. 谁能装、选哪个工作区和 Agent

- 装进库：管理员（这个阶段所有装包都是管理员，[types.md §2](../types.md#2-下层落地形式)）。
- 加进工作区：这个工作区的 owner。对话框列出调用者自己拥有的工作区让他选；带同步程序的，再列出调用者自己的 Agent 让他选（和装 skill 包时选 Agent 一样）。
- 密钥的值只能由主人本人在 Desktop 上填（`sync.set_secret`），包和安装对话框都不碰。密钥没填之前任务不启用，表处于“等数据”（`state: pending`）。

**风险。** 同步程序在 Agent 的宿主上执行、访问外部主机，带同步程序的数据源包不属于“只影响安装者自己数据”的那一档：内容类别是“在受限的环境里执行代码”（`sandboxed_code`），风险项 `sync_code`，确认页列出它要访问的主机和要的密钥名。不带同步程序的（`kind: url`）是“不含代码”。

## 5. 升级

- 版本规则同其他类型（[types.md §4](../types.md#4-六条共同规则) 规则 4）。库里换成新版本不影响已经加进工作区的数据源，和控件一样由工作区逐个升级。
- 工作区里升级一个数据源：
  - 表结构：只增字段不改类型的直接升；删字段或改类型按 `table.migrate_field` 的规则，计划里列出来，失败就整个不提交。
  - 同步程序换了、`inputs` 缺省值变了：计划里显示，确认后 `sync.put` 新版本，下一次运行用它。
  - **主机清单变了**（加了主机）或**密钥名变了**：必须重新确认，确认页单独列出新增的主机和密钥名；新的密钥没填之前任务停用。只减少主机不用重新确认。

## 6. 卸载

- 从库里卸载（`ext.uninstall`）不影响已经加进工作区的数据源，和控件一样。
- 从工作区里移除一个数据源：
  - 表和表里已有的数据**留下**，去掉 `source`，变成普通的可编辑的表。
  - 同步任务**删除**（`sync.delete`：程序、状态、运行记录、输出文件），它的密钥值一起删。要保留任务、只是不再同步的，用户在 Desktop 上停用任务（`sync.set_enabled`），不用移除数据源。

## 7. 表结构冲突

现在的规则是“最早建的那张带 `schema_id` 和 `source.def` 的表定义这个 schema”，没有登记处。包带来的表结构和工作区里已有的同一个 `schema_id` 冲突时：

- 包的字段是已有定义的超集、同名字段类型相同：可以加，新表照包的字段建。
- 否则拒绝加进这个工作区，列出冲突的字段。不改已有的表。
- 包作者的 `schema_id` 用自己的 namespace（比如 AppDoc owner 的名字），避免撞上别人的；`buckyos.` 只给系统。

## 8. 还要定的

- 数据源和控件、模板同包时的引入顺序：模板里带的表如果就是这个数据源，是否自动关联。
- 一个数据源加进多个工作区时，同步任务是共用一个还是各建一个。建议各建一个，互不影响。
- 同步任务属于 Agent，Agent 被删除时数据源怎么办：表停在最后一次的数据，状态显示“同步任务不在了”。
