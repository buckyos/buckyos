# klog 持久状态与原子应用

## 1. 概述

klog 是尚未随 BuckyOS 发布的 Raft 日志组件。feature/klog 已实现原子应用、复制逻辑时钟去重、持久全局 meta 版本、按认证主体隔离的幂等内容摘要、带版本分页、确定性 GC、安全 retention 水位及低磁盘背压。业务参数与重试规则见 [API 契约](api-contracts.md)。本文按 2026-12-31 的 `afb7e6af5` 源码核对当前格式；待实现的系统适配与升级恢复见 [接口契约](integration-contracts.md) 和 [系统生命周期](system-lifecycle.md)，不因这次文档更新改变格式版本。

## 2. 数据分类

| 数据 | 分类与生命周期 |
| --- | --- |
| `identity.json` | 持久：集群、节点、bootstrap 和设备主体绑定，以及存储准备/初始化状态 |
| `raft_log.rocks` | 持久：vote、commit、purge 和 Raft 日志，含数据库恢复所需 WAL/引擎文件 |
| `state_store.rocks/CURRENT_STATE` 与所指 generation | 持久：业务日志及索引、meta、去重结果和时钟、ID 游标、应用位置、membership、retention/GC 进度 |
| `snapshots` 中已发布归档 | 持久恢复集合的一部分；不能因文件是快照就当缓存，purge 后可能需要它追赶 |
| `.snapshot-work`、接收/发布暂存、未发布 generation | 可重建，但只按已识别的格式和引用生命周期清理；后台任务未结束不能提前删除 |
| 已退役 generation/归档 | 最后一个读取、构建或发送引用释放后回收；不能仅凭“不是当前文件”删除 |
| `.klog.lock`、`STATE_LOCK`、内存分配游标/缓存 | 运行状态；锁文件不替代锁本身，进程存活时不可通过删文件抢占目录；已持久化的 next_log_id 不属于可丢弃游标 |

系统私钥与权威身份材料由系统供应方保管，不属于 klog 业务库；配置和有效凭据仍是恢复运行的前置条件。当前 RocksDB 暂存区位于 `state_store.rocks/.snapshot-work`。清理与取消规则见 [快照与 IO 设计](snapshot-io.md)，generation 布局及预算见 [流式快照设计](snapshot-streaming.md)。

## 3. 存储策略

保留现有 RocksDB 与本地文件实现，不引入依赖。这里是 RDB 等上层能力之下的复制基础设施，依赖上层 RDB 或 NamedStore 会改变启动依赖和原子性边界，因此作为直接文件/引擎访问的基础设施例外记录。当前没有 NamedStore 写入，不涉及对象 pin。正式接入系统时仍需完成 Node Updater、备份和权限治理。

## 4. Schema 定义

- identity：JSON `schema_version:u32=1`，`cluster_id:String`、`node_id:u64`、`bootstrap_node_id:u64`、`device_did:String`、`stores_ready:bool`、`initialized:bool`；必需字段缺失、未知字段、未知版本、绑定不一致均拒绝。原子发布方式与字段语义见 [控制面](control-plane.md)。
- 状态根：`CURRENT_STATE` 以 `KLOG_STATE_LAYOUT_1` 标记布局并选择 generation；候选库校验、同步和打开成功后才发布指针。RocksDB 列族与全部引擎文件共同组成该代状态，不以单个 SST 或 WAL 作为独立恢复单位。
- Raft log：版本化 bincode envelope，格式 4；AppendLog 携带原始主体 DID、规范化内容摘要和 accepted_at_ms，后者由 Leader 生成，不使用客户端 timestamp 推进去重窗口。
- state store：meta 列族保存 m:schema_version=4、m:state_machine_meta、m:next_log_id、m:req:<JSON(DID,request_id)>、m:exp:<seen_at_ms 大端编码><scoped key> 与 d:<key>；logs 和两个二级索引列族继续使用现有布局。
- m:state_machine_meta：last_applied_log_id、last_membership、dedup_clock_ms、meta_revision、maintenance。maintenance 包含 last_log_id、retention_target、retained_through、dedup_removed、logs_removed。meta_revision 是整个 meta 集合的持久单调计数，每次成功 put 或实际 delete 原子增加，删除所有 key 也保留；put 将它作为记录版本。去重逻辑时钟取已复制 accepted_at_ms 的单调最大值。
- 去重记录：log_id、seen_at_ms、fingerprint（SHA-256 内容摘要）；只在逻辑时钟超过首次接受时间五分钟时失效。查询不删除、不续期，snapshot/restart 保留相同记录。Leader 提交 Maintain 后，按复制逻辑时钟和过期索引每批最多清理 128 项。实际日志 ID 在状态机中按提交顺序校正为单调值，防止晚提交的预分配 ID 落入已删除范围。
- 每条 Raft entry 在一个 WriteBatch 中保存业务修改、去重结果、必要 ID 游标与状态机元信息。存储错误返回 StorageError；CAS 与幂等内容冲突仍作为确定性业务结果提交应用位置，不改变业务数据。旧的绕过 Raft 的 meta 修改接口已移除。
- 三种快照策略均保存业务数据、去重记录、游标和状态机元信息。生产 Checkpoint/BackupEngine 在 mutation 锁内读取元信息并捕获同一状态点的 checkpoint，随后释放锁，物化、归档及外层发布在锁外进行。Memory/Enumerate 的小状态捕获仍在锁内并受大小上限约束。snapshot_operation 仍串行化构建和安装，取消等待方不提前释放后台任务资源，详见 [流式快照设计](snapshot-streaming.md)。
- 快照安装校验外层与内部元信息一致，业务数据和状态机位置在完整候选 generation 校验后，通过持久指针原子切换；普通 apply 仍使用 WriteBatch。内部校验和状态提交成功后才发布外层归档。进程启动时的已验证 applied 位置成为快照恢复下界；没有覆盖该下界的归档时，get_current_snapshot 按需重建。运行中复用不超过当前 applied 且覆盖恢复下界的已发布归档，增量尾部由 Raft 日志补齐，不随每次 apply 重建。读取不等待新构建的完整物化/发布；实际打开文件与必要的安装同步仍可能等待 IO。

## 5. 版本

| 对象 | 版本位置与当前值 |
| --- | --- |
| 本地身份 | `identity.json.schema_version=1` |
| Raft 持久 envelope | `KLOGFMT1` 头内的 `PERSIST_VERSION=4`；magic 尾部的 1 不是当前 payload 版本 |
| 状态库 / 枚举快照 | `m:schema_version=4` / `schema_version=4` |
| 外层快照 / Checkpoint、BackupEngine 归档 | 独立格式 5 |
| 状态目录 | `CURRENT_STATE` 的布局 1 |
| 内部网络 envelope | `NETWORK_VERSION=4`，独立于本地升级判定 |

详情见 [流式快照设计](snapshot-streaming.md)。旧的、缺失版本的非空库与未知版本被拒绝，不自动清空、升级或当作空库。格式 4 并不表示网络、存储和业务语义永远使用同一个版本维度。

## 6. 升级兼容策略

No-compat，限未发布模块。beta2.2-ver0 和当前构建清单未分发 klog_daemon，因此不提供试验格式迁移，也不修改已发布模块的 schema。readers.toml 记录未发布格式边界；正式启用前必须注册可执行 reader 和升级测试。已有实验数据需要由开发者显式保留或另选测试目录，服务不会删除旧数据。

> **规划：** 正式发布后，identity、Raft 存储、状态库、已发布快照和 CURRENT_STATE 布局统一按显式 Migration 管理，临时状态按已识别格式 Rebuild；不可把旧 voter 数据作为普通可重建缓存。reader 在停服工作副本转换，数据与版本标记由 Updater 事务提交。未知版本或损坏保持原数据；转换不可逆时不自动降级。具体登记、兼容矩阵、备份导入与版本夹具要求见 [系统生命周期](system-lifecycle.md)。系统持有的身份材料遵循其自己的 reader，klog 不重复认领私钥目录。

## 7. 扩展规则

版本内字段、序列化和语义冻结；改变结构或确定性规则必须升级相应格式，增加字段也不例外。当前没有可用于绕过版本要求的通用 extra 字段。客户端 timestamp 只表达业务时间。去重键为认证 DID 与 request_id 的组合；同键不同规范化内容返回冲突，命中和冲突都不延长窗口。凭据轮换不得改变业务主体作用域或重置去重时钟、meta_revision 和 retention 水位。身份、bootstrap 与鉴权见 [控制面](control-plane.md)；GC、retention 和磁盘准入见 [容量治理](capacity.md)。

## 8. 查询模式与验证

日志按 ID/level/source 索引查询，meta 按键或前缀加排他起始 key 查询，页面与集合版本在 mutation 锁内一起读取；版本变化使续页失效。去重按 DID 与 request_id 查询。生产快照逐文件流式归档，恢复逐记录校验完整候选库；不构建全量 payload 或整库 WriteBatch。原生 RocksDB 内存仍需通过基线观测。验证涵盖提交前失败、重启恢复、CAS 冲突、并发 snapshot/apply、快照安装失败、过期窗口后的快速重放、回拨、去重读取失败和三种快照策略互通，以及有界 GC、日志和索引原子清理、清理进度恢复、删除重建 ABA、CAS 删除、身份隔离、内容冲突、窗口边界、分页排序和过期。

对应实现：`src/kernel/klog_daemon/src/identity.rs`、`src/kernel/klog/src/state_machine/`、`src/kernel/klog/src/state_store/`、`src/kernel/klog/src/service/mod.rs`、`src/kernel/klog/src/network/request.rs`、`src/kernel/klog/src/util/persist_format.rs`。本次只更新文档并修正过时的快照锁/复用描述，不改变服务行为或登记的格式。
