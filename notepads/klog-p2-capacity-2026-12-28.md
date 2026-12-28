# klog P2：确定性 GC、retention 与低磁盘背压

## 范围与提交状态

工作目录 `/home/bucky/work/buckyos-klog`，分支 `feature/klog`。上一批 CAS、幂等与分页契约已按用户要求提交为 `fd27cc416`（`Define klog CAS, scoped idempotency and pagination contracts`）。本批容量治理保留在工作区，尚未提交；没有推送、PR 或部署。

先按持久格式设计规范编写 [容量治理设计](../design/klog/capacity.md)，再实现。用户已明确批准复用 workspace 的 fs2 依赖，使用其跨平台可用空间接口；没有引入其他依赖或更换存储引擎。

## 实现

- 去重过期索引使用 `(seen_at_ms, scoped_request_key)` 顺序；Leader 有工作时提交 Maintain，副本按复制逻辑时钟确定过期，单批最多 128 项。过期窗口包含端点，命中和冲突不续期。覆盖同键时原子替换旧过期索引，快照恢复重建索引并清理旧项。
- retention 默认关闭。管理员向 Leader 提交 through 和 expected_target，确认所有需要重放的消费者已安全越过该 ID；后台按持久目标每批最多删除 128 条日志及 level/source 索引。清理进度、计数、日志、去重和 applied position 维持事务原子性。
- 日志查询返回 retained_through，显式查询已清理范围时返回 410 LOG_TRIMMED（JSON-RPC 经 error.data），转发保留错误语义。仍在幂等窗口内的请求继续返回原 ID，即使日志已由 retention 清除。
- 状态机按提交顺序校正日志 ID，使晚提交的预分配 ID 不会重新落到清理水位之前。清空日志不回退 ID，高水位溢出拒绝应用。
- data_dir 所在文件系统每秒采样，默认低于 128 MiB 拒绝 append/meta put，达到 256 MiB 才恢复。探测错误、无样本或超过五秒的样本同样拒绝增长型写入。采样在 spawn_blocking 中执行；不因低磁盘主动停进程。
- REST 写入背压返回 507 INSUFFICIENT_STORAGE、retryable=true，JSON-RPC 返回相同错误信封。读取、meta delete、Raft 复制和 retention 管理保留；health 增加 disk/write_ready，背压时 ready 为 503，live/local_ready 仍可为 true。
- 后台维护纳入 daemon 生命周期监督，正常退出时取消，异常退出使 daemon 非零退出；失去多数派或等待超时则报告延期/结果未知，按持久进度重新检查。
- 维护周期支持 storage.maintenance_interval_ms（默认 1000，范围 10..=60000），磁盘阈值支持 storage.disk；文件配置与环境模式均有入口和参数校验。

## 验证

在 `src/` 下使用 `CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6`：

- `cargo test -p klog -p klog_daemon --offline -- --test-threads=1`：152 passed，0 failed（库 89、daemon 单测 27、集成 36）。
- `cargo clippy -p klog -p klog_daemon --all-targets --offline`：通过，与 CAS 提交前基线相比没有新增警告。
- `cargo fmt -p klog -p klog_daemon -- --check`、`git diff --check`：通过。
- 最终类型布局与 410/507 HTTP 兜底映射调整后，再运行容量相关定向测试。

新增 9 项测试：内存/RocksDB 有界 GC、窗口端点与回拨、同键替换、所有快照策略与重启、实际索引数量、清空后 ID 单调、晚提交 ID、提交前和提交后故障、磁盘恢复滞回/过期样本/探测错误、配置校验与维护任务退出监督。三节点回归覆盖待清理目标在 Leader 丢失后的继续执行、权限与水位冲突、REST/JSON-RPC 经 follower 的 410，以及低磁盘时的写入拒绝、复制/读取/管理可用性和恢复。

测试使用隔离端口和临时目录；低磁盘通过高于实际容量的测试阈值模拟，没有填满磁盘。一次快照测试将磁盘归档错误交给仅支持枚举载荷的内存后端，已改为正确的目标；一次集成测试的 TOML 新键赋值方式错误，已修正为表插入。以上均在全量通过前修复。

## 联动与边界

内部网络、持久 envelope、state store 和各类快照升为未发布格式 4，identity.json 仍为 1。同步更新 readers.toml、持久/API/健康设计、README 与 TODO。旧实验格式明确拒绝，不自动升级或删除；正式启用前仍需可执行 Node Updater reader。

已检索正式中文文档、SDK、buckyos-api、分发的 cmd_skills、Cargo workspace、bucky_project.yaml、rootfs 和 scheduler：正式文档关于 klog 未随系统安装的描述仍准确，未发现上述接口的外部消费者。本批未新增系统安装、调度、SDK 或前端入口，也不改变 system-config 直接依赖 etcd 的启动规划。

主要实现入口：`src/kernel/klog/src/state_store/store.rs`、`state_store/{memory,rocksdb}.rs`、`capacity.rs`、`network/server.rs`、`service/mod.rs`、`health.rs`，以及 `src/kernel/klog_daemon/src/{maintenance,config,lifecycle,main}.rs`。

本批不自动推断消费者确认进度，不提供 TTL 自动删业务日志。首个消费者接入时仍需实现安全水位汇总；当前管理员提交的目标就是删除授权。清理限速不足时可能积压，需按实测写入速率调节周期。

RocksDB 逻辑删除不等于立即释放空间，compaction、旧快照和 Raft log 仍占盘。磁盘准入是节点本地保护，不预留空间，也不阻止副本继续接收复制；突发写入、共享磁盘上的其他进程、快照和 compaction 仍可能造成真正的磁盘满与 Fatal。

未执行完整 workspace 测试、buckyos-build.py、在线 Zone DV、真实多 OOD/真实磁盘满或长期大容量验收。GC 的五分钟时间边界通过复制时间输入验证，未额外等待真实五分钟做端到端长跑。实际清理吞吐、物理空间回收、监控告警、阻塞 IO/查询资源预算和大快照优化仍是后续工作。
