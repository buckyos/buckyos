# klog 运行健康与控制面隔离

本实现位于未发布的 `feature/klog`，健康接口自身不改变持久格式，也不接入 system-config 冷启动；容量治理的持久格式边界见 capacity.md。健康接口位于 admin listener，使用现有签名认证；仅 `node`、`admin` 主体可访问，并继续服从 `admin.local_only`。

## 健康接口

| 请求 | 含义 | HTTP 状态 |
| --- | --- | --- |
| `GET /klog/admin/health` | 引擎存活及本地状态快照，不发起多数派探测，`ready=null` | 引擎存活且未排空为 200；Fatal、Shutdown、排空为 503 |
| `GET /klog/admin/ready` | 本地已加入且应用成员配置，再检查 Leader 与多数派是否可达及磁盘写入准入，`ready=true/false` | 就绪为 200，其余为 503 |

`live` 表示 Raft 引擎仍运行；`draining` 表示 daemon 已进入退出流程；`local_ready` 要求引擎可用、未排空、本地 membership 包含自身、成员配置已应用。全新节点可以 `live=true` 且 `local_ready=false`。业务与节点转发入口在本地不可用时返回 503，Raft 复制和管理入口继续可用，以完成加入、追赶与诊断。

readiness 的多数派探测限时 800 ms。Leader 调用 OpenRaft `ensure_linearizable` 确认多数派并等待读屏障应用；Follower/learner 使用本节点签名，请求已知 Leader 的 admin readiness，附带 `leader_only=true`，禁止继续转发。响应须对应相同 Leader、term 和完整 membership log ID，且包含当前节点；探测前后本地 term、Leader、membership 发生变化时返回未就绪。管理端地址必须对节点可达，`admin.local_only=true` 的跨机器访问需要本地代理。

readiness 是某个时刻的服务能力检查，不能保证紧随其后的请求一定成功；调用方仍须处理切主、超时和重试。它也不保证 Follower 的所有业务数据已追平。普通查询保持最终一致；强一致查询沿用 Leader 屏障。失去多数派时，health 仍可返回 200，readiness 返回 503；不因此重启进程，等待网络或副本恢复。

响应还包含 `reason`、`raft_error`、Raft 角色、term、Leader、最后日志与应用位置、snapshot/purged 位置、membership log ID、成员集合、Leader 复制进度、最近多数派确认间隔，以及四类认证缓存的容量、占用、缓存准入的累计接纳/拒绝数。计数只在本进程有效，health 本身会占用 admin 凭据额度。响应还包含 maintenance（清理预算、已确认批数、失败和慢请求、上一轮停止原因与当前等待时间；见 [容量治理](capacity.md)）以及 disk（可用字节、阈值、采样年龄、背压原因）和 write_ready。低磁盘/探测失效时 live 与 local_ready 可保持 true，但 write_ready=false、readiness 返回 503；append/meta put 返回 507，读取、Raft 和管理继续可用。磁盘状态变化记录 warning；尚未接入系统监控采集器、外部容量告警和快照耗时指标。

## Fatal 与退出

daemon 同时监视 HTTP 与维护任务、Raft metrics 和退出信号。Raft `running_state=Err`、意外 Shutdown、metrics 通道关闭或任一 HTTP/维护任务意外结束均为失败，最终退出码非零。正常 SIGTERM/ctrl-c 在成功排空后退出码为零。

触发退出后先标记 draining、取消 auto-join，取消维护任务，再通知全部 listener 停止接收并排空请求。等待 auto-join 取消和 HTTP 排空共用 3 秒限时，超时取消剩余 server 任务并报告失败；之后显式关闭 Raft，另限时 3 秒。健康与业务入口也直接读取 Raft 状态，不依赖 supervisor 恰好先获得调度。状态存储和生产 Raft RocksDB IO 已转入有界 blocking 任务，异步超时不撤销已经开始的操作。之后仍持有节点身份锁，另用五秒等待快照、状态与 Raft IO 排空；失败/超时进入非零进程退出路径。详细取消与恢复边界见 [快照与 IO 设计](snapshot-io.md)。

## 重放缓存与配额

签名仍沿用 30 秒凭据与 5 秒时钟容差。全进程共享 `(DID, jti)` 重放索引，跨 listener 使用同一凭据也会被拒绝；有效凭据不会为了腾出容量被提前淘汰。过期索引按到期时间回收，并归还所属额度；状态不跨进程重启保留。

签名验证、角色授权、转发成员与来源校验通过后才占用额度，401/403 校验失败不消耗容量。按实际入口分配额度，不因主体有多种角色而借用其他入口容量：

| 分区 | 请求 | 默认总容量 | 默认单主体容量 |
| --- | --- | ---: | ---: |
| raft | vote、append-entries、install-snapshot | 100000 | 50000 |
| forward | 节点间 data/meta 转发 | 100000 | 50000 |
| admin | 成员管理、节点/管理员的状态和健康请求 | 10000 | 2000 |
| client | 客户端业务、普通 read/write 主体的 cluster-state 发现 | 100000 | 20000 |

业务或节点转发缓存耗尽不占用 Raft、admin 容量。每个分区同时限制单个主体和所有主体总量；这些是凭据存留数量上限，不是每秒速率限制。四类入口仍共享进程、CPU 和索引锁，不提供操作系统资源隔离。其他请求处理中失败仍保留凭据以防重放，重试必须重新签名。

容量耗尽返回 HTTP 429，错误码 `OVERLOADED`、`retryable=true`、`Retry-After: 1`；1 秒是退避建议，不承诺届时一定释放容量。重复使用凭据仍返回 401，角色不符返回 403。

配置可按实际请求速率和凭据存留时间调整，省略分区时使用默认值；提供分区时必须同时设置两个正整数，且 `per_principal <= capacity`：

```toml
[security.replay.client]
capacity = 100000
per_principal = 20000

[security.replay.forward]
capacity = 100000
per_principal = 50000
```

独立 `KLOG_SECURITY_FILE` 中去掉 `security.` 前缀。当前配置仍通过重启生效。该改动没有提供响应签名或安全传输，原有 HTTP 信任边界见 [控制面设计](control-plane.md)。

## 对应实现与回归

- `src/kernel/klog/src/health.rs`：健康快照与多数派探测。
- `src/kernel/klog/src/auth.rs`：按入口和主体限额、跨入口重放拒绝、业务可用性检查。
- `src/kernel/klog/src/network/server.rs`、`src/kernel/klog/src/rpc/server.rs`：接口与共享健康状态。
- `src/kernel/klog_daemon/src/lifecycle.rs`、`src/kernel/klog_daemon/src/lifecycle_tests.rs`：Fatal、排空、异常退出和故障回归。
- `src/kernel/klog_daemon/tests/runtime_health.rs`：未入群、三节点多数派丢失/恢复、业务和转发容量耗尽后的复制及管理可用性。

在 `src/` 下执行 `cargo test -p klog -p klog_daemon -- --test-threads=1`。测试中的 listener 启动等待只表示端口能够响应；就绪断言使用独立 readiness 探测。
