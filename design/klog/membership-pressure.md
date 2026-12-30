# 成员变化与控制面压力交叉验证

本机隔离场景使用真实签名、RocksDB、五个独立 daemon 和临时数据目录，不连接三台专用 VM，也不依赖已激活 Zone。

## 场景与判定

1. 三 voter 加两个 learner，追平后限制查询扫描和 Client/Forward 重放缓存；两个快速主体耗尽 Client/Forward 单主体预算，同时第三个独立主体每 200 ms 执行真实稀疏查询；必须实际出现 QUERY_BUDGET_EXCEEDED 和带 Retry-After 的 OVERLOADED。
2. 仅保留两个旧 voter 在线，发起三到五 voter 变更。必须观察到联合配置 `[1,2,3]`、`[1,2,3,4,5]`，版本尚未应用且无 quorum，才重启 Follower 并终止 Leader；不能用 sleep 猜测中断点。
3. 恢复两个旧 voter 和一个新增 voter，选出新任期 Leader，提交联合配置。独立集合判定要求两组分别满足 2、3 的 quorum。
4. 在联合配置下持续写入，等待 Leader purge 超过离线节点的 applied，再启动该节点。限速 Raft TCP 代理只改变传输节奏，不更改请求内容；必须观察接收临时文件、超出已发布快照大小的预留，以及两路缓存拒绝和第三个主体的扫描拒绝计数同时前进，再确认快照及应用位置追平，以及恢复出的联合配置与原版本完全一致。
5. 只保留一个旧 voter 加两个新增 voter，证明即使新组有多数，联合配置仍无 quorum、readiness=false，管理诊断有界返回且不能续接。恢复原节点后再次确认 quorum。
6. 拒绝陈旧 HTTP/CLI 计划和当前版本下更换目标的请求。CLI 默认计划不写入；用新版本续接既定目标后收敛到五 voter，再次执行旧计划必须失败。
7. 稳定配置恢复后再写入，五副本逐条回读所有确认日志。停止并回收查询任务，等待真实令牌 TTL/时钟宽限期后检查 Client/Forward 缓存归零；快照预留收敛到唯一已发布快照的实际字节数（总预算包含已发布快照，不能要求归零）、峰值不超总预算；运行中及干净退出后 scratch 均为空且仅有一个 generation。

health/capacity 单次请求设两秒上限；组合探测须在四秒内完成。这是本机回归超时门槛，不是生产控制面 SLO。后台负载仅保存计数、最大响应时间和首个异常，避免结果采集本身无界增长。Raft/Admin 缓存继续承担正常业务，验证容量有界且未因缓存满拒绝，不要求它们归零。

## 执行与证据

仓库根目录执行：

```bash
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6 uv run --no-project --offline python \
  src/kernel/klog_daemon/tools/run_validation.py \
  --scenario unit-membership-pressure \
  --scenario cluster-membership-pressure --timeout 180
```

统一入口记录源码与构建产物、用例结果。阶段诊断在 `membership-events.jsonl`，最终通过摘要在 `membership-report.json`；失败保留整个 state，成功保留白名单诊断并删除数据库和测试私钥。没有观察到联合配置、实际快照追赶或压力重叠就失败，不当作降级通过。

本场景复现并修复了已提交 joint 配置在 Leader 中断后无法通过管理入口完成的问题。续接需管理员审查当前版本和目标，命令及 retain 策略见 [恢复运维](recovery.md)。增加 CLI 与计划输出字段，未改变落盘结构、Raft 格式或业务 RPC，也未增加依赖。

## 范围限制

只覆盖三到五 voter 的扩容中断；缩容、替换目标组合和重叠管理员请求的排队/取消仍需扩展。此次资源判定覆盖认证条目、快照临时预留、代际目录及子进程回收，不代表小时级 RSS 稳定或真实磁盘掉电安全。跨 VM、完整五十万条和长跑由操作者独立执行。

## 对应实现

- `src/kernel/klog_daemon/tests/membership_pressure.rs`
- `src/kernel/klog_daemon/tests/membership_pressure/support.rs`
- `src/kernel/klog_daemon/tests/common/fault_proxy.rs`
- `src/kernel/klog/src/network/server.rs`、`src/kernel/klog/src/recovery.rs`
- `src/kernel/klog_daemon/src/admin.rs`
- `src/kernel/klog_daemon/validation.toml`、`src/kernel/klog_daemon/tools/run_validation.py`

## 本机故障时序

压力夹具使用 1–2 秒选举区间、100 ms 心跳，生产默认配置不变。故障注入前等待所有副本复制到基线；观察到 Leader 的 joint 后，先要求存活 Follower 也持有相同的未提交 membership 版本，再做拒绝探测和重启。原先沿用 150–300 ms 的短选举区间，曾在 joint 尚未复制到存活 Follower 时提前切主，使指定中断点无法到达；这种执行仍判失败，不能当作恢复验证通过。当前仍实际验证仅旧侧多数不可提交、恢复新旧 quorum 后可提交及后续显式切主，不延长业务写入确认预算。

快照追赶的观察门槛是停机后才提交到 Leader 的 joint 日志位置；离线节点不可能在停机前拥有该条目。必须观察到携带该 joint 的接收/安装，才解除代理限速并认定追赶完成。不得使用停机前较早的一次 applied 采样：该节点随后可能继续应用旧日志，重启时按恢复下界本地重建的快照会高于早期采样，却不代表已经接收到新 Leader 的快照。
