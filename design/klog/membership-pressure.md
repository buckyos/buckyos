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

扩容场景保留接收临时文件与压力计数同步推进的判定；下述缩容/替换场景另外覆盖角色变化与旧 Leader 的快照恢复。重叠管理员请求排队/取消仍需扩展。进程故障不代表真实磁盘掉电或独立物理故障域；小时级资源结论必须来自对应长跑结果。

换主阶段的 20 秒等待预算覆盖一致 Leader 探测，不因内部 5 秒子等待提前结束；未在预算内选出并确认双侧 quorum 仍失败。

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


## 缩容、替换中断组合

`cluster-membership-transitions` 在 Linux 本机同一组五进程和数据目录内依次执行四个组合：五到三 voter 缩容、三 voter 中替换一个节点，各覆盖保留和移除变更发起时的 Leader。目标按实际选举结果选择；替换的新成员已作为 learner 追平，属于既有身份晋升，不模拟磁盘毁损后的新设备供应。

每轮先恢复所需的稳定配置并等待所有副本追平，再完成以下验证。复用节点的 Client/Forward 缓存可能已被上轮填满；因此每轮要求两路新产生的缓存拒绝和第三主体新产生的扫描拒绝，不要求刚启动的两个快速负载线程先重新经历一次准入。缓存真实归零在最后按 TTL 单独检查。

1. 只留下旧组多数、新组不足多数，确认 joint 已复制到存活 Follower、尚未应用，再重启该 Follower 并 SIGKILL 原 Leader。随后恢复足够节点，确认实际在线的新 Leader、任期增长以及相同 joint 版本提交。
2. 在 joint 下写入 32 条确认日志，等待 purge 超过原 Leader 已持有的 joint 日志位置。原 Leader 重启后必须安装高于该位置的快照并追平；恢复出来的 joint 版本、两组 voter 不变。后台查询与认证压力保持运行，但不将其计为接收临时文件阶段的精确压力重叠；该强断言由扩容场景负责。
3. 先让目标组中的节点担任 Leader，再仅保留包含该 Leader 的新组多数、旧组不足多数，检查 readiness、强读和管理变更拒绝；避免仅向 Follower 诊断就宣称验证了 Leader quorum。Follower 转发到已停止 Leader 时，允许既有 `502/LEADER_UNAVAILABLE`；仍核对错误类型，不把任意 HTTP 失败计为 quorum 证明。
4. 恢复 quorum，拒绝陈旧版本和改写 joint 既定目标；CLI 计划不写入，当前版本续接后必须形成唯一稳定配置。以实际提交后的配置和版本核对结果，不只看 CLI 是否收到成功响应。当前 OpenRaft 0.9.26 在 `retain=true` 下允许移出 voter 集的受理者继续任 Leader；不能把已不具备投票资格等同于已经退位。
5. 先停止全部移出 voter 的节点，确认目标 voter 组选出在线 Leader，再重启旧节点，确认其跟随新 Leader 且仍是 learner、版本不回退；当前采用 `retain=true`，不等价于彻底删除节点。Leader 强读并等待五副本应用到确认位置后逐条回读本轮历史；Follower 的本地回读不占用被压力耗尽的同一 Forward 主体预算。最终干净停机并分页重开五份 RocksDB，核对成员版本/集合、应用水位和全部确认日志，不能仅抽查最后一页。

快速回归：

```bash
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=2 uv run --no-project --offline python \
  src/kernel/klog_daemon/tools/run_validation.py \
  --scenario unit-membership-transitions \
  --scenario cluster-membership-transitions --timeout 360
```

只使用本机 loopback、临时端口及 runner 的独立 state 目录。无需等待 VM，不调用 `prepare`，不使用 VM inventory 或 lab 锁。测试输出默认在仓库 `src/target/klog-validation/`，不要将数据库放入空间紧张的 `/tmp` tmpfs。

## 本机成员长跑

`local-membership-soak` 是显式选择的 ignored 场景。沿用同一组节点、持久数据和身份循环上述四种组合；每轮起点至少间隔 60 秒，间隔期间继续查询压力和控制面探测。每轮进行 32 条确认写，故障恢复期间写入暂停；不是固定到达率压测，也不是持续写入与 retention 的组合。后者沿用 [清理与恢复长跑](retention-recovery.md)。

```bash
KLOG_MEMBERSHIP_SECONDS=3600 \
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=2 uv run --no-project --offline python \
  src/kernel/klog_daemon/tools/run_validation.py \
  --scenario local-membership-soak --timeout 4200
```

时长范围 300–86400 秒，默认 3600 秒；24 小时分别把时长和 runner 的 timeout 改为 `86400`、`88200`。实际完成时间还包括最后一轮、认证 TTL 等待、干净停机与原始库核验；超时必须失败，不能将部分执行算通过。至少覆盖全部四个组合，最多 1440 轮，确认历史最多 46128 条。复用进程和数据目录指每轮不重新初始化；故障注入仍会按步骤重启指定进程。

每轮记录五节点 RSS、数据目录实际磁盘占用以及 health/capacity，保护线为单 daemon RSS 768 MiB、数据目录 1 GiB；单快照上限 128 MiB、快照总临时预算 512 MiB。日志历史有意增长，指标是阶段采样，不能据此宣称稳态平台或连续采样峰值；诊断日志在数据目录外，不计入 1 GiB 数据保护线，长跑前应为完整产物保留磁盘空间。负载统计仅保存计数、最大耗时和首个异常，阶段证据按 JSONL 流式写入。

runner 对 `membership-report.json` 再判定组合计数、时长、确认历史条数、五副本重开/资源回收和采样范围，并和 `membership-events.jsonl` 的逐轮结果交叉核对；缺报告、缺组合、缺阶段记录或时长不足均失败。短回归不计为长跑通过。成功保留摘要和诊断，失败保留完整现场，不以重跑覆盖原结果。

本轮还修复活动 RocksDB 文件被后台清理移走时快照大小预估误报 ENOENT 的启动竞态：只跳过预估阶段枚举后消失的文件，其他元数据错误仍失败，冻结 checkpoint/归档检查和实际字节预算仍严格执行。确定性测试先枚举再移除文件，另向元数据读取注入权限、IO 和路径类型错误验证不会吞掉其他失败。没有更改生产协议、落盘结构、SDK、内置运维 skill 或第三方依赖；`doc/zh_CN/` 对 klog 尚未接入系统的描述仍适用。

新增入口：`src/kernel/klog_daemon/tests/membership_pressure/transitions.rs`、`src/kernel/klog_daemon/tools/tests/test_membership_report.py`。
