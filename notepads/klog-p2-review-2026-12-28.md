# klog P2 复核与后续顺序

后续进展：第 1 项中的 Raft Fatal、readiness 和认证缓存隔离已完成，验证与剩余边界见 [实施记录](klog-p2-runtime-health-2026-12-28.md)。下文保留原 P1 基线审查。

## 基线与结论

基于 feature/klog 的 P0 `431799478` 和 P1 `719fc8a44`，以当前源码为准；本轮只整理问题，没有实现 P2，也没有部署。P1 的完整测试为 126 passed，提交前再次通过 fmt 与 all-target clippy（保留已有告警）。短跑、单机多进程测试不能代表跨机器故障与长期容量验收。

system-config 的多 OOD 复制规划直接使用 etcd，klog 不再承担其冷启动。后续可以让 system-config/etcd 先提供 klog 的集群身份、bootstrap 指定和信任配置；这些接入目前尚未实现。不能为了 klog 引入相反的启动依赖。

建议先做运行健康和控制面资源隔离，再明确业务接口语义、治理容量，随后改快照与阻塞 IO。恢复运维、故障验证随实现推进。系统安全传输、凭据供应和持久格式接入属于正式启用的前置条件，不能按普通性能优化无限后置。

## 1. 第一批：运行健康与控制面资源隔离

### 已确认的代码事实

- `src/kernel/klog_daemon/src/lifecycle.rs` 监视 HTTP listener 任务和退出信号，没有监视 OpenRaft 的 running_state/Fatal，也没有明确调用 Raft.shutdown 的收尾流程。`src/kernel/klog/src/network/server.rs::handle_cluster_state_request` 返回成员与角色信息，正常处理该诊断请求时固定返回 HTTP 200，没有独立 liveness/readiness。
- 因此 listener 仍在并不表示复制引擎还能工作；新节点未加入、失去 quorum、Raft 因 IO 错误停止，需要不同于“进程活着”的状态。该生命周期缺口由源码确认，本轮未注入真实磁盘错误复现。
- `src/kernel/klog/src/auth.rs` 的重放缓存最多 100,000 条，main 将同一 KLogAuth 共享给四类入口。缓存插入在权限检查之前；缓存满时新凭据被拒绝。因此已认证业务流量造成的缓存压力会连带影响 Raft/管理认证。它是资源隔离问题，不能通过关闭防重放解决。
- 已有 HTTP body/concurrency/timeout 限制和 trace_id，但缺少 auth-cache 占用、apply/commit 差距、复制落后、磁盘空间、snapshot 大小/耗时、拒绝原因等可采集指标。热路径仍有较多逐请求 info 日志。

### 建议交付

监视 Raft 致命状态并停止业务接流/按明确错误退出；区分存活、本地恢复完成、成员已加入、可写/可强一致读取。正常分区应进入不可写或降级状态，不自动清库重建，也不靠反复重启恢复 quorum。定义有期限的停止接流、请求收尾、自动加入任务结束和 Raft shutdown 顺序。

按 peer/admin/client 隔离重放缓存或为控制面保留容量，并设置业务主体配额和可观测的过载响应；拒绝越权请求不应消耗控制面预算。保留认证、签名和防重放保证。输出上述关键指标和结构化错误，复用已有设施；如需新依赖，按 AGENTS 先确认。

### 验收

致命存储错误后不可继续报告业务 ready；故障码能被 node-daemon/测试 supervisor 识别。业务请求达到容量上限时，健康 peer 的心跳、投票和必要管理请求仍能进行。分区与恢复、未加入节点、被移除节点、SIGTERM 都有明确状态和有界结束时间。

## 2. 业务接入前明确：CAS、幂等和分页契约

后续进展：已按 [API 契约](../design/klog/api-contracts.md) 实现，验证与边界见 [实施记录](klog-p2-api-contracts-2026-12-28.md)。以下发现保留为 P1 基线的历史审查依据。

### 已确认的代码事实

- `src/kernel/klog/src/state_store/store.rs::apply_entry` 的 meta revision 取当前记录 revision + 1；删除移除记录，重建从 1 开始。因此 `put -> revision 1 -> delete -> put -> revision 1` 后，持有旧 revision 1 的请求仍能通过数值相等的 CAS。这是跨删除生命周期的 ABA，需要明确版本承诺，不能把当前计数当成跨生命周期唯一版本。本轮为源码推导，未新增动态复现。
- append 去重键是全局 request_id，未按认证主体或业务服务分区，也不检查同键不同 payload；窗口内返回首次结果。这是已有行为，不能未经协议决定直接换语义。
- `src/kernel/klog/src/rpc/client.rs::fill_append_defaults` 为缺少 request_id 的调用生成新 ID；上层重新发起一次缺 ID 的调用会得到新 ID。超时重试必须复用业务幂等键，并重新签发 HTTP 凭据；不能把超时解释为“肯定没写入”。
- `KLogMetaQueryRequest` 只有 key/prefix/limit，没有 continuation cursor；超过一页的 prefix 列表缺少完整遍历协议。日志支持 ID 范围，但返回项数限制不等于扫描成本限制。

### 建议交付与验收

在第一个业务调用方接入前固定 meta 的删除重建版本语义（例如持久世代或采用已复制版本），补 ABA 回归；固定 request_id 的唯一性范围、重复 payload 规则及超时重试方式。为完整遍历提供明确 cursor/截断标记和一致性说明。形成客户端可照用的重试样例，禁止直接复制“所有错误自动重试”。协议/状态变化同步更新版本、文档和测试；未发布格式仍可按仓库规则直接调整，不增加无必要的旧实验兼容层。

## 3. 长期运行优先：容量治理

后续进展：已实现确定性 GC、显式安全水位 retention、索引清理、低磁盘背压、有预算的多批追赶、磁盘轮询隔离与本地容量诊断，见 [容量治理设计](../design/klog/capacity.md)。下列发现保留为 P1 基线，具体消费者接入与大容量长跑仍待完成。

### 已确认的代码事实

- `src/kernel/klog/src/state_store/rocksdb.rs::lookup_recent_request_id` 判断过期但不删除 `m:req:`；只有覆盖同一个 key 或整体安装状态时才会替换/清理。持续使用不同 request_id 会积累历史记录，快照也会携带它们。
- 业务日志与 level/source 索引没有 retention/watermark/容量配额。`src/kernel/klog/src/logs/rocksdb.rs::purge` 清理的是 Raft 协议日志，不会清理已经应用的业务日志。

### 建议交付

先回收过期去重记录，再确定业务日志保留策略。GC 的过期边界和删除范围必须由已复制状态决定（沿用 P0 的复制逻辑时钟/提交的回收水位），不得让各副本按本机墙钟自行删数据。物理 compaction 可在本地执行，但逻辑状态须一致。

业务 retention 取决于第一个消费者的语义：诊断日志可按策略保留；承载消息重放或业务恢复时，需要消费者确认水位。禁止简单套一个 TTL 删除尚需重放的数据。清理业务数据、索引和相关元信息时保留原子性，并保证日志 ID 不回退。加入低磁盘水位、限写/背压与清理进度。

### 验收

连续产生大量唯一 request_id 后，过期记录可被有界分批回收；窗口内重试结果不变，副本/重启/快照恢复一致。retention 后日志和索引一致，ID 单调，磁盘压力不会变成无解释的 Raft 停机。容量目标依据实际消费者与测试确定，不用短跑 TPS 推断。

## 4. 大状态运行：快照、阻塞 IO 与查询资源

后续进展：已完成有界 blocking 派发、取消后的锁/额度保持、快照安装与后续 apply 排序、数据盘内暂存区和异常/重启清理，并修复真实传输的接收句柄不可读问题；见 [快照与 IO 设计](../design/klog/snapshot-io.md)。以下代码事实保留为 P1 基线；全量快照、长锁和查询字节预算仍待治理。

### 已确认的代码事实

- `state_store/store.rs::build_state_snapshot` 在 mutation 锁内构建完整快照；默认 BackupEngine 经 `collect_snapshot_files_recursive` 将所有文件读入 Vec，之后再序列化。接收/加载快照也会全量读取；恢复 `replace_with_db` 把全量替换放入一个 WriteBatch。这是当前正确性优先的实现，不是已完成的流式方案。
- `state_machine/machine.rs::get_current_snapshot` 仅复用位置恰好等于当前 applied 的快照，落后时重建。不能直接删除这条保护，它还承担 P0 的“状态已提交、快照尚未发布”恢复路径；优化前须确认 OpenRaft 的快照和日志保留边界。
- RocksDB 同步 get/iterator/write/backup 直接运行在多处 async 方法中。异步 HTTP timeout 无法保证抢占这些同步调用。只把任务搬进 spawn_blocking 也不能替代扫描预算与取消设计。
- 日志和 meta 查询上限均为 2,000 项；meta value 最大 256 KiB，单页仅 value 就可能约 500 MiB，尚未计编码与副本。属性过滤可扫描大量未命中记录。此处是配置上界推导，非实测内存峰值。
- RocksDB 快照归档临时目录使用 std::env::temp_dir，未与 data_dir 的容量预算绑定；中断后的 staging、backup 临时文件清理也需完善。

### 建议交付与验收

优先隔离阻塞 IO、限制任务队列与查询扫描/响应字节预算。明确请求取消、超时后仍可能完成的操作和指标。快照优化分开做：短锁固定一致状态点，流式/分块归档，有界恢复提交或隔离新库后安全切换；保留 P0 的故障原子性。区分可复用快照和必须重建的恢复状态，并保护正在发送/加载的快照引用。

在明显大于当前单测的数据集上测量 snapshot/build/install 的峰值 RSS、临时盘、写入停顿、选举稳定性和查询尾延迟；用清晰资源预算验收。增加 snapshot 期间切主、文件发布边界崩溃、大量不命中的查询和请求取消回归。

## 5. 运维闭环：恢复、成员维护、故障验证

后续进展：新增分级恢复诊断、带计划/成员版本的管理员晋升、替换及 learner 清理，以及真实 TCP 分区和成员响应丢失回归，见 [恢复运维](../design/klog/recovery.md)。以下保留原始待办背景；一致灾备校验/导入、系统授权编排和跨机器专项验证仍未完成。

当前 add/promote/remove/change 与正常重启已覆盖，但“有 HTTP 管理接口”还不等于可运维。仍需：

- 可审计的成员操作工具：展示最新成员版本和复制进度，明确保留 voter/quorum，支持端点迁移、节点替换和失败后的继续操作。learner 加入后、晋升前中断，当前重启保留 learner，应能明确诊断并由管理操作继续。
- 区分 Raft 复制快照与灾备：提供身份 + 两库的一致备份/恢复规则，校验集群身份和格式；恢复到原节点、替换节点、全体失去 quorum 是不同操作。后者不能自动 bootstrap，不能以删除 identity.json 作为恢复手段。
- 保留已有单机三进程、重启、切主、P0 存储错误/快照原子性测试；它们不是空白。新增可重复的网络分区/延迟/丢包、磁盘满/IO 故障、快照断点、认证过期/轮换、长时间离线节点追赶与滚动重启测试。
- 现有 `.github/workflows/dev-tests.yml` 的 cargo test 会覆盖 workspace 单测；建议另设可定位的 klog 故障/长跑任务，明确环境限制，正式验收不能把跳过网络测试当作集群通过。

验收用例随 1–4 的改动同步补齐，不留到全部实现后才做。真实多机 OOD、长期运行和系统安装/升级仍需单独验收。

## 6. 正式启用前的系统条件

- **传输保护**：当前 peer URL 是 HTTP，请求签名不认证响应。优先验证现有 rtcp/NodeGateway 安全链路能否承载所需 peer/admin 路由，绑定预期设备身份，覆盖双向数据、超时与回连；不能只靠可信网段，也不能仅在远端放一个 HTTPS 终结点。选择复用路径后再改端点模型。
- **身份与授权供应**：系统提供稳定的 node_id/DID、唯一 cluster.id/bootstrap 事实和最小权限；明确静态信任表向系统配置过渡、热更新、撤销及设备密钥更换。当前身份绑定 DID，换密钥不只是 reload PEM。认证重放缓存不跨进程持久化，重启窗口的重放保证须和传输、操作幂等一起定义。
- **启动与调度**：由 system-config/etcd 的可用配置供应启动 klog，确定单 OOD 退化模式、目标 voter 数与 learner 状态。联动 src/bucky_project.yaml、rootfs、scheduler/node-daemon；目前只有 Cargo workspace 成员，服务尚未随系统安装。
- **持久格式**：正式分发前冻结内部网络/状态 schema，补 Node Updater 可执行 reader 登记、备份和升级验证；readers.toml 的未发布审查说明不能代替正式 reader。

以上不能因为 P0/P1 package 测试通过就宣称已完成。真正跨机器启用前，传输与身份条件必须先满足。

## 建议下一次开发范围

先完成第 1 项的最小闭环：Raft Fatal 监视、分层 readiness、认证缓存控制面隔离及压力/故障回归，同时给容量/快照暴露基础指标。随后收口第 2 项，先确认删除重建 CAS 与幂等键的契约，再推进去重 GC、业务 retention 和快照优化。

待确定的产品参数只有三类：首个消费者与重放需求；保留时长/容量和目标负载；实际多机安全路由及凭据供应方。未确定前不预设删数据策略、不新增通用组件或第三方依赖。
