# klog P2：运行健康与控制面隔离实施记录

## 范围与状态

在 `/home/bucky/work/buckyos-klog` 的 `feature/klog` 上，基于 P1 `719fc8a44` 完成 P2 第一组运行健康与认证容量隔离。本批按用户确认提交到本地 `feature/klog`，提交标题为 `Add klog health supervision and isolate authentication budgets`；未推送、创建 PR 或部署到真实节点。此前的 [P2 复核记录](klog-p2-review-2026-12-28.md) 保留为 P1 基线审查。

## 已实现

- daemon 监视真实 OpenRaft `running_state`、Shutdown 和 metrics 通道。Fatal 或 HTTP 任务意外退出会标记 draining、取消 auto-join、排空全部 listener，再显式关闭 Raft并以非零状态退出。auto-join 取消与 HTTP 排空共用 3 秒限时，Raft 关闭另限时 3 秒。
- admin 新增签名保护的 health/ready。health 区分引擎存活、本地已应用的成员状态与 draining；ready 经 800 ms 多数派探测确认写入路径，Follower/learner 通过已知 Leader 的 admin 接口探测，并校验 term、membership 和 Leader。多数派丢失返回 503，不触发 daemon 重启；恢复后可重新就绪。
- 业务和内部转发入口拒绝未加入、成员配置未应用、Fatal 和排空状态的新请求；Raft 与管理入口保持自身处理路径。普通查询仍是最终一致，readiness 不表示 Follower 数据完全追平。
- 认证缓存按 Raft、节点转发、管理、业务分配独立总容量与单主体配额。跨 listener 保留统一重放拒绝；只在签名和授权通过后占用缓存，不淘汰未过期记录。容量耗尽返回 429 `OVERLOADED`、`retryable=true` 和 `Retry-After: 1`。普通业务主体的 cluster-state 发现使用业务额度。
- 健康报告暴露日志/应用/快照/purge 位置、成员、复制进度、最近多数派确认间隔，以及各缓存的容量、占用和准入计数。完整接口与配置见 [运行健康设计](../design/klog/runtime-health.md)。

## 验证

本机复用现有离线依赖，构建环境设置 `CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6`；GCC 15/RocksDB 的构建参数与 P1 相同。

- `cargo test -p klog -p klog_daemon --offline -- --test-threads=1`：136 passed、0 failed、0 ignored；包括 79 项 klog 单测、25 项 daemon 单测和 32 项集成测试。日志 `/tmp/klog-p2-full-tests.log`。
- 新增 10 项回归：4 项认证配额/并发重放/发现额度/配置边界，3 项生命周期，3 项真实 daemon 集群健康与容量隔离。原有成员回归增加“移除节点重启后不可就绪”，SIGTERM 回归增加退出码检查。
- 真实 OpenRaft 状态机注入 `StorageError`，确认 Fatal 后全部监听关闭、auto-join 取消、健康不可用、失败写未进入业务状态。另验证排空期间拒绝业务读、跨 RPC/forward listener 重放拒绝、意外 listener 退出及排空超时。
- 本机三进程集群停止两个副本，确认存活节点 readiness 为 503、health 为 200、进程 PID 不变；恢复副本后 readiness 与写入恢复。
- 将测试缓存容量调小，确定性填满业务及转发分区：返回 429，但 Raft 持续复制，其他副本追上应用位置，管理接口及 readiness 正常。越权请求不增加业务缓存占用。
- `cargo fmt -p klog -p klog_daemon -- --check` 通过；`cargo clippy -p klog -p klog_daemon --all-targets --offline` 通过。按告警消息和文件与 P1 提交前日志对比，没有新增诊断；原有告警保留。日志 `/tmp/klog-p2-clippy.log`。
- `git diff --check` 通过；本轮新增/修改文档的本地相对链接核对通过。

容量测试首次运行因测试代码使用 TOML Value 的字符串值解析入口读取整篇配置失败；改为 `toml::from_str` 后，独立回归与完整测试均通过。

## 联动与未验证范围

本轮新增健康 HTTP 接口、429 错误码和可选内存缓存配额配置；同步更新 klog/daemon README、控制面设计和运行健康设计。持久 schema、Raft 请求格式、身份文件格式均未变，没有引入依赖。

已检索 `doc/zh_CN/`、`sdk/zh_CN/`、`buckyos-api`、`buckyos_admin` 手册、构建清单、rootfs 与 scheduler：正式文档只描述 klog 未接入/不随系统安装，仍然准确；未发现消费这些健康接口或配额字段的 SDK、共享类型和分发手册，因此本轮不修改它们。Cargo 已包含两包，未新增系统服务部署入口。

没有运行全 workspace 测试、完整 `buckyos-build.py`、在线 Zone DV 或真实多 OOD 部署。此次是本机单元与多进程回归，不是跨机分区、真实磁盘满、长期大流量、快照高负载的验收。退出与探测限时不能抢占同步阻塞 IO，四个认证分区仍共享进程 CPU 和索引锁；磁盘容量告警、快照耗时统计与监控采集器仍待完成。

后续按既定顺序明确 meta 删除重建 CAS、request_id 范围与重试契约、meta 分页，再推进确定性 GC、retention 和资源预算。正式接入前仍需安全传输、系统身份配置供应、Node Updater reader 和多 OOD 验证。
