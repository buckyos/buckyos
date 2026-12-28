# klog P2 查询预算与大状态基线实施记录

工作目录 `/home/bucky/work/buckyos-klog`，分支 `feature/klog`。先按授权提交上一批测试入口、结果判定与有界压测：`4e24a0cdc Add bounded klog benchmarks and strict validation evidence`。本轮查询预算和资源基线改动未提交；没有推送、PR、部署或真实 Zone 操作。

## 交付

- 查询限制从返回条数扩展到候选行、原始扫描字节、JSON 响应字节及存储执行时间，默认 10000 / 32 MiB / 4 MiB / 1000 ms。RocksDB 全量、source、level 正反向遍历和 meta 读都覆盖。时间包括锁/额度排队，取消后遍历协作退出；仍不强行中断单次原生 IO。
- 超限用 HTTP 422 / `QUERY_BUDGET_EXCEEDED` / 非重试错误表达，不返回半页或伪造结束；meta 额外预读计扫描，不计本页响应。完整响应再以 JSON 计数 writer 校验，并预留 RPC 外壳。Raft apply、GC、快照及恢复不受业务查询额度影响。
- 复用 `klog_bench resource`、标准库、已有 rand/serde 与统一入口，提供固定种子、三档规模、RSS/目录空间采样、快照恢复逐项比对。资源场景显式选择，常规 all 不运行大数据测量。

配置与语义见 [查询资源设计](../design/klog/query-resources.md)。没有新增依赖。服务持久结构、快照格式与 Raft 命令仍为 4，identity 仍为 1，不需要变更未启用模块的迁移 reader。只新增本地查询配置和预算错误码；状态管理器的内部分页结果增加 has_more，对外仍是原 next_cursor/revision。搜索确认没有模块外的共享类型/SDK/前端消费者；正式文档仍准确描述 klog 未随系统发布，cmd_skills 无 klog 操作入口。模块 readme、内部 API/IO/验证文档和 TODO 已同步。

## 验证

- 常规完整入口 `src/target/klog-validation/query-full-final/result.json`：189 个记录通过、0 失败、0 未执行。Rust 186 项（库 108、daemon 30、压测工具 5、集成 43），Python 集合 1 项包含 15 个回归，正常/切主压测 2 项。
- 新增预算回归覆盖两种存储、索引双向稀疏扫描、字节/转义边界、meta 预读、取消释放锁与额度、排队超时、预算与 Raft apply 隔离；真实三节点验证 Follower 转发、REST/JSON-RPC 错误、游标失效、后续写入及 readiness。
- 首次集成失败是夹具把纯换行当作非空日志内容，被现有输入检查拒绝；改为带非空字符的转义内容后定向和完整验证通过，原现场保留在 `/tmp/klog-query-targeted-01`。
- 大状态三档全部通过：`src/target/klog-validation/query-resource-final/result.json`。每档逐页比较所有恢复日志、逐 key 比较 1000 条 meta，核对 next_log_id；没有采样缺失或数据差异。通过后入口删除大数据库，保留报告。
- `cargo fmt`、all-target clippy 和 `git diff --check` 通过，原有 clippy 告警保留；日志 `/tmp/klog-query-clippy.log`。最后只改工具帮助文案和单测临时目录的跨平台写法，压测单测另行复跑，日志 `/tmp/klog-query-bench-final.log`。

没有运行完整 workspace 测试、buckyos-build.py、系统 DV、跨 OOD、真实 ENOSPC 或长跑；Windows/macOS 资源测量也未执行。Linux RSS 入口在不支持的平台显式未执行。

## 资源基线

机器 AMD Ryzen 7 5800X，约 47 GiB RAM，数据位于工作目录的数据盘；没有使用空间紧张的 `/tmp` tmpfs。每条日志 payload 1024 字节，另有 1000 个同尺寸 meta，固定 seed=1、同步写、BackupEngine，debug 构建、播种后热缓存；每种查询执行 5 次，下面是均值，不是稳定 P99/SLO。

| 日志条数 | 百条查询 ms | 无索引稀疏 ms | source / level 稀疏 ms | 快照 MiB | 构建 / 恢复秒 | 进程 VmHWM MiB | 目录分配峰值 / stage 逻辑峰值 MiB |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 20,000 | 3.26 | 25.62 | 67.68 / 59.64 | 22.8 | 1.16 / 1.39 | 150.5 | 91.3 / 45.6 |
| 100,000 | 3.77 | 37.64 | 144.88 / 138.88 | 109.4 | 5.01 / 6.47 | 544.1 | 438.2 / 218.9 |
| 500,000 | 3.41 | 36.98 | 148.66 / 138.68 | 542.8 | 22.94 / 31.60 | 2311.4 | 2172.3 / 1085.6 |

三类稀疏查询每次均在 10000 行停止，没有随整个状态量扫描到末尾。50 万条时普通查询阶段的 RSS 约 108 MiB，快照构建阶段采样约 1704 MiB、恢复阶段约 2311 MiB：下一优先项应是快照流式归档、恢复内存和临时空间预算，同时保留原子性；暂不据此优先做 group commit 或批量写优化。

目录峰值包含测试源库、恢复目标库和 stage，按 inode 对分配块去重；stage 列是命名空间逻辑大小，不等于额外物理占用。100 ms 采样不能捕获所有瞬间尖峰。基线没有 Raft 日志、网络、副本并发和 daemon 外层 SnapshotManager 发布成本，也未播种幂等去重记录；不能直接换算成生产单节点资源上限。

机器可读摘要保存在 [资源基线 JSON](klog-resource-baseline-2026-12-28.json)，包含实际测量源码摘要和原始报告相对路径。测量后仅修改了帮助文案与跨平台单测路径，测量实现不变。复跑命令见查询资源设计。
