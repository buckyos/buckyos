# klog 持久状态与原子应用

## 1. 概述

klog 是尚未随 BuckyOS 发布的 Raft 日志组件。本次 feature/klog 修复存储失败、非原子应用、快照状态点和本地时间去重四项 P0。HTTP/JSON-RPC 的业务参数不变，内部 Raft AppendLog 增加 leader 接收时间，内部网络、持久 envelope 与 state store 使用格式 2。

## 2. 数据分类

持久数据包括 raft_log.rocks 的 vote、commit、purge 和日志，state_store.rocks 的业务日志、meta、去重结果、应用位置与 membership，以及 snapshots 中已发布的快照。临时快照文件、备份解包目录和进程内分配游标为可重建状态；临时文件不得被当作当前快照。

## 3. 存储策略

保留现有 RocksDB 与本地文件实现，不引入依赖。这里是 RDB 等上层能力之下的复制基础设施，依赖上层 RDB 或 NamedStore 会改变启动依赖和原子性边界，因此作为直接文件/引擎访问的基础设施例外记录。当前没有 NamedStore 写入，不涉及对象 pin。正式接入系统时仍需完成 Node Updater、备份和权限治理。

## 4. Schema 定义

- Raft log：版本化 bincode envelope，格式 2；AppendLog 携带 accepted_at_ms，由处理请求的服务端生成，不使用客户端 timestamp 推进去重窗口。
- state store：meta 列族保存 m:schema_version=2、m:state_machine_meta、m:next_log_id、m:req:<request_id> 与 d:<key>；logs 和两个二级索引列族继续使用现有布局。
- m:state_machine_meta：last_applied_log_id、last_membership、dedup_clock_ms。去重逻辑时钟取已复制 accepted_at_ms 的单调最大值。
- 去重记录：log_id、seen_at_ms；只在逻辑时钟超过首次接受时间五分钟时失效。查询不删除、不续期，snapshot/restart 保留相同记录。容量回收不在本次范围内。
- 每条 Raft entry 在一个 WriteBatch 中保存业务修改、去重结果、必要 ID 游标与状态机元信息。存储错误返回 StorageError；CAS 冲突仍作为确定性业务结果提交应用位置。
- 三种快照策略均保存业务数据、去重记录、游标和状态机元信息。快照构建与 apply 共用锁，锁内取得对应同一状态点的完整内容。该方案优先保证正确性，快照期间写入等待；流式/短锁优化后续评估。
- 快照安装校验外层与内部元信息一致，业务数据和状态机位置一次提交。快照先写入临时文件并校验外层元信息，内部校验和状态提交成功后才发布文件。若中断发生在状态提交之后、文件发布之前，重启的 get_current_snapshot 从持久状态重新生成快照；已有快照落后于应用位置时也刷新，避免日志清理后留下无法追赶的快照。读取按日志位置选择，不以墙钟决定进度。

## 5. 版本

state store 显式标记版本 2；枚举快照携带 schema_version=2；Checkpoint/BackupEngine 使用 v2 magic/prefix。旧的、缺失版本的非空库与未知版本被拒绝，不自动清空、升级或当作空库。

## 6. 升级兼容策略

No-compat，限未发布模块。beta2.2-ver0 和当前构建清单未分发 klog_daemon，因此不提供试验格式迁移，也不修改已发布模块的 schema。readers.toml 记录未发布格式边界；正式启用前必须注册可执行 reader 和升级测试。已有实验数据需要由开发者显式保留或另选测试目录，服务不会删除旧数据。

## 7. 扩展规则

版本内字段、序列化和语义冻结；改变结构或确定性规则必须升级格式。客户端 timestamp 只表达业务时间。request_id 仍为当前全局日志中的去重键；同键不同 payload 在有效窗口内返回首次结果，这次不扩大协议范围。身份、bootstrap 与鉴权见 control-plane.md；容量治理与系统接入仍待完善。

## 8. 查询模式与验证

日志按 ID/level/source 索引查询，meta 按键或前缀，去重按 request_id。快照全量扫描/备份和恢复仍可能消耗大量内存。验证涵盖提交前失败、重启恢复、CAS 冲突、并发 snapshot/apply、快照安装失败、过期窗口后的快速重放、回拨、去重读取失败和三种快照策略互通。

对应实现：src/kernel/klog/src/state_machine/、src/kernel/klog/src/state_store/、src/kernel/klog/src/service/mod.rs、src/kernel/klog/src/network/request.rs、src/kernel/klog/src/util/persist_format.rs。
