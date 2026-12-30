# 存储中途故障与故障域升级：本机验收

## 分支和范围

上一批缩容/替换中断、成员长跑入口和快照预估竞态修复已提交到 `feature/klog`：`4bc249d97`（Validate interrupted membership transitions and tolerate snapshot estimate races）。本批是该提交后的未提交改动；没有 push 或 PR。

本次仅使用 `buckyos-klog` 本机工作目录与新建的有界镜像。未连接、prepare、重启或硬停三台 VM，也没有操作 PVE 宿主、共享磁盘、网桥或系统安装目录。

## 实现

- 每个 SnapshotResources 独立持有 `cfg(test)` IO 故障状态，记录命中阶段、errno、成功字节与预留字节。没有生产开关、环境变量注入接口或新依赖。
- 4 个矩阵测试内部执行 48 组故障：归档/发布 16，接收 4，暂存/解包/候选代及指针同步 24，发布后目录同步与进程重开 4。检查写入实际进度、旧 generation/快照完整性、applied/membership、完整日志字段、meta revision、去重返回原 ID、陈旧 CAS 拒绝及预算释放。
- 发布前失败保留旧状态；发布后同步失败不能作为持久化成功，purge 保持屏障，重开后恢复完整已发布状态。进程退出不当成物理断电证明。
- 本机隔离入口增加 `--fault eio`，状态库放入 128 MiB ext4/dm 镜像，Raft 日志与外层快照保留在健康盘。O_DIRECT SST 读取确实返回 EIO；klog 快照构建在 checkpoint 临时 MANIFEST 的 fdatasync 返回 Input/output error。测试关闭数据库、恢复映射并 fsck，再重开核对 ACK、重放保留日志和幂等/CAS。
- runner 支持显式 `exclude_cases`，默认库测试排除需要特权挂载的设备测试，由手动场景执行。SIGTERM 复用现有 owned process-group 清理和失败报告；测试保证子进程确实回收。没有按 UID 扫描终止进程。
- backing file、dm UUID、映射表、控制序号和清理失败都有拒绝断言。未提供挂载证明明确 `not_run`；卸载/dm/loop 清理不完整不能通过，失败镜像保留。

## 执行证据

均在仓库根目录执行；Cargo 使用 `CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=2`，Python 使用 `uv run --no-project --offline python`。

| 验证 | 结果及位置 |
| --- | --- |
| 库与 daemon 回归，加矩阵别名单独留证 | 140 库测试 + 31 daemon 测试 + 4 矩阵别名，共 175 passed、0 failed、0 not_run；矩阵已包含在库测试内，不把别名再算作不同覆盖。`src/target/klog-validation/local-storage-regression-20261230/result.json` |
| 最终矩阵（补严完整字段和去重原 ID 断言后） | 4 passed，内部 48 组合全命中；`src/target/klog-validation/local-storage-content-final-20261230/result.json` |
| 真实状态 SST EIO | 初轮与完整字段复验均通过；最终 `src/target/klog-validation/local-state-eio-content-final-20261230/result.json`，内层 1 passed、0 failed、0 not_run。errno=5，实际 MANIFEST fdatasync 错误留在 command.log；卸载/dm remove/loop detach 成功，镜像已删除 |
| 原有真实 ENOSPC 回归 | 通过；`src/target/klog-validation/local-enospc-regression-20261230/result.json`，多数派及原身份恢复检查保持，镜像清理完成 |
| 缺少隔离证明负例 | 0 passed、0 failed、1 not_run，符合预期；`src/target/klog-validation/local-storage-no-proof-20261230/result.json`。没有创建或操作故障设备 |
| Python 工具回归 | 83 tests、OK；`src/target/klog-storage-python.log` |
| 格式及静态检查 | `cargo fmt --manifest-path src/Cargo.toml -p klog -p klog_daemon -- --check` 通过；`cargo clippy --manifest-path src/Cargo.toml --offline -p klog -p klog_daemon --all-targets` 通过，仍有既有告警，见 `src/target/klog-storage-clippy.log` |

全模块回归之后，只清理了测试注入包装的冗余闭包告警并收紧新增测试断言；相关矩阵和真实 EIO 已按最终源码复验。最终矩阵和 EIO 报告的 Rust/Python/TOML 源文件摘要与本机当前内容相符。旧现场保留，不覆盖早期报告。

未运行全 workspace 测试、完整系统 build/安装或 Zone DV；本次没有改服务协议、共享类型、存储格式、依赖、scheduler 或安装接入。公开中文文档 `doc/zh_CN/{architecture-layers,kernel-storage}.md` 仍准确描述 klog 未接入系统，本批内部测试不改变其内容；SDK 和内置 cmd_skills 无对应测试入口引用。同步更新内部 `design/klog/{fault-drills,test-coverage,validation}.md`。

## 剩余范围和恢复责任

本次真实 EIO 是存储层状态 SST 探针与 checkpoint MANIFEST 错误，不代表所有非 WAL 位置、三节点 quorum、daemon Fatal 或设备断电都已覆盖。archive、receive、generation 逐位置真实 EIO、间歇故障及外部写者在预留后耗尽空间的真实竞争，仍应独立留证；确定性错误矩阵不能替代它们。

测试脚本会修复本轮映射、运行 fsck 并重开数据库，这些是明确的外部运维动作，不是生产无人值守介质自愈。无法确认恢复或清理完成时失败保留现场，不 bootstrap、不更换身份。

待 VM 长跑结束并独占实验室后，依次执行专用 Follower 硬停、Leader 硬停、两台 VM 不可用；每例要有 VM/磁盘/run owner 身份校验、外部控制端保存的 intent/ACK/unknown、boot ID 变化、完整历史和恢复清理。再建立三台独立物理宿主/本地盘及电源、交换机、控制端故障域清单。具体准入和判定见 `design/klog/fault-drills.md`，这些步骤本轮保持 planned/not_run。
