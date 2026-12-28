# klog 快照暂存与阻塞 IO 实施记录

## 基线和提交

容量治理前批已按用户要求提交为 `4c85943a0`（Bound klog maintenance work and expose capacity diagnostics）。本轮改动继续位于 `/home/bucky/work/buckyos-klog` 的 feature/klog，未提交、未推送、未提 PR，也未部署系统节点。

## 改动

- 状态机操作、Raft RocksDB 操作和快照编解码/文件持久化移入有界 blocking 任务；锁与额度在派发后由任务持有。取消等待不会释放正在工作的额度或让后续写入越过它。
- 快照构建、加载和安装串行化；安装在派发前取得独占 installation 锁，后续 apply 等待其完成，防止已取消的安装稍后覆盖新状态。旧快照清理在打开返回文件后执行。
- checkpoint/backup 工作目录改为 `state_store.rocks/.snapshot-work/stage-<UUID>/payload`。guard 清理普通退出/错误，数据库独占打开后清理合法遗留 stage，保留未知文件且不跟随符号链接；复制前检查工作区可用空间。
- daemon 在节点身份锁下、启动服务前清理未发布的外层快照文件；正常停止服务后继续限时五秒排空存储，超时非零退出。
- 真实三节点测试发现接收文件原本只写，安装回读时触发 Bad file descriptor/Fatal；改为读写创建，补齐从接收句柄到安装的回归。

主要入口：`src/kernel/klog/src/state_store/store.rs`、`state_store/rocksdb.rs`、`logs/rocksdb.rs`、`state_machine/machine.rs`、`state_machine/snapshot.rs` 和 `src/kernel/klog_daemon/src/main.rs`。方案及边界见 [快照与 IO 设计](../design/klog/snapshot-io.md)。

## 验证

最终 `cargo test -p klog -p klog_daemon --offline -- --test-threads=1`：165 passed、0 failed、0 ignored，包含库 98 项、daemon 单测 29 项、集成 38 项。此前快照定向 20 项、阻塞 IO 定向 4 项及真实快照传输单项也通过；最终完整运行包含之后增加的取消安装用例。构建使用已有 `CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6`，没有改依赖源码。

fmt、all-target Clippy、git diff --check 通过。Clippy 保留既有 OpenRaft 大错误类型及旧代码告警，没有新增告警类别。完整日志在 `/tmp/klog-snapshot-io-full-final.log`，lint 日志在 `/tmp/klog-snapshot-io-clippy-final.log`。

三节点新回归 `tests/snapshot_io.rs` 明确等待 Leader purge 越过离线 Follower 的应用位置，再恢复 Follower，检查快照位置、本地日志、幂等结果及重启清理。它验证实际安装路径，不能由最终一致查询转发替代。容量旧回归在连续重启后的管理写入前重新确认 Leader，避免沿用切主前的 ID；200 断言及错误内容仍保留。

## 格式、联动和剩余工作

无新依赖、无持久/归档/Raft 命令格式变化，仍为 4；新增目录仅为可丢弃暂存数据，不需要 reader 转换。内部库的保存快照方法改为接收 owned KSnapshotData；仓库调用点已联动。更新了模块 README、持久/容量/健康设计和 TODO。正式文档、buckyos-api、SDK/前端和 cmd_skills 没有该实验模块的消费入口；正式文档关于“不随系统安装”的表述仍成立。

仍全量编码/解码快照，读取完整状态时仍持有 mutation 锁；查询扫描/响应字节预算、流式归档、内存/临时空间硬配额和大规模恢复尚未完成。复制前空间检查不是物理预留，无法覆盖共享盘和 compaction 的全部峰值。未跑全 workspace、完整系统构建、已激活 Zone DV、真实多主机/磁盘耗尽、大容量 RSS/停顿长跑或 Windows 行为验收。
