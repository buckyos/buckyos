# klog 独立模型与本机业务历史验证

这组测试只使用本机临时目录和回环端口，不需要已激活的 Zone、PVE 权限或专用 VM。覆盖存储契约和有限业务历史，不代表任意工作负载的线性一致性证明。

## 存储交叉验证

`unit-library` 增加 `test_persistent_rocksdb_pair`，让 OpenRaft StoreBuilder 同时使用 RocksDbLogStorage 和 RocksDbStateStore。保留原来 RocksDB 日志＋内存状态的套件。OpenRaft 存储契约测试会直接调用日志方法，使用底层日志实例；生产安装/purge 持久化屏障仍由 state_machine_safety 和真实 daemon 集群测试验证。

`unit-state-model` 的参考实现仅使用 std/serde，不调用生产 apply、去重、游标或状态库实现。固定边界加已有 rand 的三个种子（1、42、0x5eed）产生操作序列，同一序列分别送入 Memory、RocksDB Enumerate、Checkpoint、BackupEngine。每步比较响应、全部保留日志、过滤/倒序/范围查询、分页 meta、全局 revision、复制时钟、清理计数和 applied 水位，并穿插快照恢复及磁盘库重开。

明确覆盖：

- request ID 的 principal 隔离、同内容重试和内容冲突，TTL 的第 300000/300001 毫秒、时钟回退、重试不延长期限。
- 有空洞的日志 ID、分批 128 条 GC/retention、已清理范围的 Trimmed、日志删除但 TTL 内去重仍返回旧 ID、不复活已清理日志。
- put/delete CAS、空值判断、ABA、跨键全局 revision、中文/非 ASCII 键顺序、游标版本失效。
- Memory 恢复是快照往返；只有 RocksDB 的 drop/open 是持久重开，二者不混称崩溃恢复。

模型的 append 内容字段固定 timestamp/node/level/source/attrs，消息变化决定测试指纹。它直接构造状态机请求，不验证 HTTP 的摘要算法；真实请求摘要与编码由业务历史、手写 wire fixture 和既有 api_contracts 测试覆盖。它也不是随机成员变化或物理掉电模型。

执行前保存实际 `model-trace-*.json`。指定 `KLOG_MODEL_REPLAY` 可在新目录重放一个序列；接受 1～4096 个操作，空序列拒绝。固定种子重放操作，不保证重现 OS 调度。

## 业务历史与判定

`cluster-business-history` 创建独立三进程集群，每例记录自身请求和故障结果：

1. Leader 处理 append 后丢回复；Follower 转发完成后丢回复；丢回复后停止原 Leader，再在新 Leader 重试。代理完整读取请求体，取得上游成功响应后丢弃回复。断言上游确实返回 append ID、客户端结果未知、重试返回同 ID、改内容冲突、另一 principal 使用相同 request ID 得到独立结果。
2. 同 revision 的两个 CAS 与另一 key 的写、强读同时发起；检查只有一个竞争写成功，并继续执行删除、重建、旧 revision 拒绝及各节点强读。
3. 所有 Raft 代理断开后，原 Leader 的日志/meta 强读不能成功；恢复连接后原进程重新提供与确认写一致的强读。此例是全部节点失去 quorum；保留多数派且隔离旧 Leader 的定向拓扑另待补充。
4. 手写 REST 与 JSON-RPC 请求和 Rust 客户端交叉重试/读取，逐字段核对中文内容、时间、node、level、source、attrs 和 request ID，避免只用同一生成函数构造期待值。

`events.jsonl` 在调用前同步 intent，完成后保存结果。记录 principal DID、endpoint、实际 method/params、单调时钟起止、响应字段或错误码及未知结果，不记录认证头和私钥。操作投影从记录的请求参数读取；检查器再核对参数与投影一致。`history.json` 是完成历史，`history.verdict.json` 保存判定及一个合法顺序。丢回复场景另存 `upstream.json`，用于证明目标阶段确实命中。

检查器共用独立状态模型，跨所有 key 保留全局 revision；不按 key 独立放行。已确认操作遵守返回早于另一调用开始的实时约束。超时写可能在客户端结束后提交，因此不把超时结束时刻当作提交上界；搜索包括未生效和已生效的分支。成功 append 允许 ID 空洞，未知 append 候选来自观察到的 ID 与下一个可用 ID。

每段最多 20 次调用、20 个观察 ID、100000 次搜索，时间跨度小于 240 秒。范围外、请求事实不一致或搜索耗尽返回 Inconclusive，回归不能通过；找到合法顺序为 Valid，穷尽支持范围而没有合法顺序为 Invalid。负例覆盖 ACK 后丢数据、陈旧强读、同 request ID 返回新 ID、双 CAS 成功、ABA 旧值成功写回、跨键 revision 错误。正例覆盖未知写未提交、已提交及客户端超时后提交。

当前历史检查的 append 使用固定非消息字段，日志/元数据都是小集合完整强读。TTL/retention 在独立状态模型验证，未纳入并发历史搜索；分页并发、后台 retention、超过 TTL 的长历史、成员变化和多数派分区组合不在这一检查器的支持范围。服务在健康阶段出现意外错误会使回归失败，不按任意“未知错误”放行。

## 运行及重放

在仓库根目录运行；GCC 15 环境沿用已有 CXXFLAGS，本机并行度可降低为 2：

```bash
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=2 \
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_validation.py \
  --scenario unit-state-model --scenario unit-history-checker \
  --scenario cluster-business-history --keep-passed --timeout 240
```

`--keep-passed` 保留成功序列和历史；失败现场默认保留。输出目录包含统一 `result.json`、逐例命令日志及 `state/`，从日志找到具体 trace/history 路径。重放时把下面变量替换为实际文件的绝对路径：

```bash
KLOG_MODEL_REPLAY=/absolute/path/model-trace-0.json \
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=2 \
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_validation.py \
  --scenario unit-state-model --keep-passed --timeout 240

KLOG_HISTORY_REPLAY=/absolute/path/history.json \
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=2 \
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_validation.py \
  --scenario unit-history-checker --case replay_saved_business_history --keep-passed
```

历史重放只重做判定，不重新制造网络故障或真实调度。没有指定历史文件时，该测试会验证内置历史的 JSON 往返，不能把它当成外部历史已经重放。

本机代理隔离场景在初始成员收敛和解除隔离后，另要求三节点 readiness/write_ready 在 30 秒总预算内满足，再执行历史操作；成员列表可见不等于已应用。故障窗口内的强读拒绝仍直接判定，不由 readiness 等待或业务重试跳过。

## 模型暴露的恢复竞态

重复 checkpoint 恢复产生多个 SST 后，候选库后台 compaction 可能在 `sync_tree` 枚举后删除旧 SST，安装因此报 ENOENT。修复是在校验和 flush 后关闭候选库，等待后台工作结束，再计量和同步稳定目录；随后重开候选库，在既有锁和指针持久化顺序内发布。同步或重开失败时旧指针仍有效，不通过忽略缺失文件弱化屏障。

新增 quiesced 子进程中断点，覆盖候选句柄关闭但尚未发布的窗口；连同 prepared/published/synced，分别验证重启恢复旧或新完整状态。格式、协议和依赖不变。每次安装增加一次候选库重开；大状态追平耗时和资源影响需在 VM 长跑结束后另行测量。

本轮执行、初次失败及最终通过证据见 [本机验证记录](../../notepads/klog-model-history-2026-12-30.md)。

## 对应实现

- `src/kernel/klog/src/test/{common,openraft_suite}.rs`
- `src/kernel/klog/src/state_store/rocksdb/generation.rs`
- `src/kernel/klog_daemon/tests/{state_model,history_checker,business_history}.rs`
- `src/kernel/klog_daemon/tests/common/{reference,history,fault_proxy}.rs`
- `src/kernel/klog_daemon/validation.toml`

多 seed 的实际输入、回执、批次预算及定时工作流见 [多 seed 回归](seed-regression.md)。
