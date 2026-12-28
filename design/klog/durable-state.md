# klog 持久状态与原子应用

## 1. 概述

klog 是尚未随 BuckyOS 发布的 Raft 日志组件。feature/klog 已实现原子应用、复制逻辑时钟去重和完整快照。已增加持久全局 meta 版本、按认证主体隔离的幂等内容摘要及带版本分页，本批增加确定性 GC、安全 retention 水位及低磁盘背压，内部网络、持久 envelope 与 state store 使用格式 4；业务参数与重试规则见 [API 契约](api-contracts.md)。

## 2. 数据分类

持久数据包括 raft_log.rocks 的 vote、commit、purge 和日志，state_store.rocks 的业务日志、meta、去重结果、应用位置与 membership，以及 snapshots 中已发布的快照。临时快照文件、备份解包目录和进程内分配游标为可重建状态；临时文件不得被当作当前快照。RocksDB 暂存区现位于 state_store.rocks/.snapshot-work；该可丢弃目录以及阻塞任务派发、取消和重启清理规则见 [快照与 IO 设计](snapshot-io.md)，当前 generation 布局与流式快照版本见 [流式快照设计](snapshot-streaming.md)。

## 3. 存储策略

保留现有 RocksDB 与本地文件实现，不引入依赖。这里是 RDB 等上层能力之下的复制基础设施，依赖上层 RDB 或 NamedStore 会改变启动依赖和原子性边界，因此作为直接文件/引擎访问的基础设施例外记录。当前没有 NamedStore 写入，不涉及对象 pin。正式接入系统时仍需完成 Node Updater、备份和权限治理。

## 4. Schema 定义

- Raft log：版本化 bincode envelope，格式 4；AppendLog 携带原始主体 DID、规范化内容摘要和 accepted_at_ms，后者由 Leader 生成，不使用客户端 timestamp 推进去重窗口。
- state store：meta 列族保存 m:schema_version=4、m:state_machine_meta、m:next_log_id、m:req:<JSON(DID,request_id)>、m:exp:<seen_at_ms 大端编码><scoped key> 与 d:<key>；logs 和两个二级索引列族继续使用现有布局。
- m:state_machine_meta：last_applied_log_id、last_membership、dedup_clock_ms、meta_revision、maintenance。maintenance 包含 last_log_id、retention_target、retained_through、dedup_removed、logs_removed。meta_revision 是整个 meta 集合的持久单调计数，每次成功 put 或实际 delete 原子增加，删除所有 key 也保留；put 将它作为记录版本。去重逻辑时钟取已复制 accepted_at_ms 的单调最大值。
- 去重记录：log_id、seen_at_ms、fingerprint（SHA-256 内容摘要）；只在逻辑时钟超过首次接受时间五分钟时失效。查询不删除、不续期，snapshot/restart 保留相同记录。Leader 提交 Maintain 后，按复制逻辑时钟和过期索引每批最多清理 128 项。实际日志 ID 在状态机中按提交顺序校正为单调值，防止晚提交的预分配 ID 落入已删除范围。
- 每条 Raft entry 在一个 WriteBatch 中保存业务修改、去重结果、必要 ID 游标与状态机元信息。存储错误返回 StorageError；CAS 与幂等内容冲突仍作为确定性业务结果提交应用位置，不改变业务数据。旧的绕过 Raft 的 meta 修改接口已移除。
- 三种快照策略均保存业务数据、去重记录、游标和状态机元信息。快照构建与 apply 共用锁，锁内取得对应同一状态点的完整内容。构建现已流式化，仍在一致性锁内，写入等待；短锁优化尚未实现。
- 快照安装校验外层与内部元信息一致，业务数据和状态机位置在完整候选 generation 校验后，通过持久指针原子切换；普通 apply 仍使用 WriteBatch。快照先写入临时文件并校验外层元信息，内部校验和状态提交成功后才发布文件。若中断发生在状态提交之后、文件发布之前，重启的 get_current_snapshot 从持久状态重新生成快照；已有快照落后于应用位置时也刷新，避免日志清理后留下无法追赶的快照。读取按日志位置选择，不以墙钟决定进度。

## 5. 版本

state store 显式标记版本 4；枚举快照携带 schema_version=4；外层快照及 Checkpoint/BackupEngine 归档使用版本 5，状态目录的 CURRENT_STATE 使用独立布局版本 1，详见 [流式快照设计](snapshot-streaming.md)。旧的、缺失版本的非空库与未知版本被拒绝，不自动清空、升级或当作空库。

## 6. 升级兼容策略

No-compat，限未发布模块。beta2.2-ver0 和当前构建清单未分发 klog_daemon，因此不提供试验格式迁移，也不修改已发布模块的 schema。readers.toml 记录未发布格式边界；正式启用前必须注册可执行 reader 和升级测试。已有实验数据需要由开发者显式保留或另选测试目录，服务不会删除旧数据。

## 7. 扩展规则

版本内字段、序列化和语义冻结；改变结构或确定性规则必须升级格式。客户端 timestamp 只表达业务时间。去重键为认证 DID 与 request_id 的组合；同键不同规范化内容返回冲突，命中和冲突都不延长窗口。身份、bootstrap 与鉴权见 control-plane.md；GC、retention、磁盘准入和剩余边界见 [容量治理](capacity.md)；系统接入仍待完善。

## 8. 查询模式与验证

日志按 ID/level/source 索引查询，meta 按键或前缀加排他起始 key 查询，页面与集合版本在 mutation 锁内一起读取；版本变化使续页失效。去重按 DID 与 request_id 查询。生产快照逐文件流式归档，恢复逐记录校验完整候选库；不构建全量 payload 或整库 WriteBatch。原生 RocksDB 内存仍需通过基线观测。验证涵盖提交前失败、重启恢复、CAS 冲突、并发 snapshot/apply、快照安装失败、过期窗口后的快速重放、回拨、去重读取失败和三种快照策略互通，以及有界 GC、日志和索引原子清理、清理进度恢复、删除重建 ABA、CAS 删除、身份隔离、内容冲突、窗口边界、分页排序和过期。

对应实现：src/kernel/klog/src/state_machine/、src/kernel/klog/src/state_store/、src/kernel/klog/src/service/mod.rs、src/kernel/klog/src/network/request.rs、src/kernel/klog/src/util/persist_format.rs。
