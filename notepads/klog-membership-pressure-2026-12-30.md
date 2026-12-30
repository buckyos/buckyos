# klog 成员变化与控制面压力交叉记录

## 提交与范围

本轮先按授权将上一批二进制校验诊断、错误摘要及手册修正提交为 `c17b5e614 Clarify VM binary validation failures and refresh workflow`，分支 `feature/klog`。之后的本轮修改保留在工作区，未提交、未推送、未提 PR。

本轮仅使用本机隔离进程、临时凭据和数据目录，没有连接、重启或部署三台测试 VM；操作者的小时长跑由操作者另行执行。

## 实际缺陷与修复

五进程回归先将成员从三 voter 扩展至五 voter，但只保留两个旧 voter 在线，确定观察到未应用的联合配置。重启其中一个 Follower 后终止 Leader，再恢复满足两组 quorum 的节点。新 Leader 可以提交联合配置并恢复业务 readiness，原管理入口却一直拒绝 joint 状态，返回 `409 / NOT_LEADER / undergoing a configuration change`。原始复现保存在 `/tmp/klog-membership-repro-2`。

OpenRaft 的两步成员变更由原调用方驱动；中断后不能假定它会自动执行第二步。服务端现允许 admin 在 quorum 屏障、已应用的联合配置和当前 expected_membership 下，只续接持久配置的最后一组 voters。旧版本、不同目标和其他竞争成员操作仍拒绝。新增 CLI `resume-membership`，默认输出计划，执行须明确 `--apply --expected-membership`。

原请求的 retain 选择未持久化，不能自动推断删除意图。CLI 续接用 retain=true，退出 voter 集合的旧节点保留为 learner，后续单独审查清理。正常选主、日志与快照追赶继续自动恢复；这里只增加管理员或预授权控制面对中断成员操作的明确续接。恢复诊断和操作手册已同步修正。

未增加依赖、未改变落盘结构、Raft envelope 或业务 RPC。CLI 增加命令及计划字段，recovery 增加动作提示。检查了公开中文文档及内置 cmd_skills；公开稿仅说明 klog 未接入系统安装，当前描述未变，内置手册未调用独立的 klog admin，因此无需联动修改。未改变 workspace、构建清单、rootfs 或 scheduler 接入。

## 最终验证

最终严格场景报告：`src/target/klog-validation/membership-pressure-final-3/result.json`，2 passed / 0 failed / 0 not_run。

- 独立集合 oracle 与五进程联合配置交叉场景通过。分别验证只有旧组多数、只有新组多数都不能获得联合 quorum，强读和续接被拒；当前计划续接成功，陈旧 HTTP/CLI 计划与临时改目标被拒。
- 三路负载：两个快速主体耗尽 Client/Forward 单主体额度；第三主体每 200 ms 扫描查询。快照接收窗口必须同时观察接收文件、额外空间预留、两路缓存拒绝及第三路扫描拒绝计数增长。重启后重新确认缓存压力，避免使用故障前的累计计数冒充压力命中。
- 离线节点的 applied 已落后于 Leader purge，实际安装快照后回读联合配置及原成员版本；最后稳定为五 voter，再写入并逐条核对五副本的 97 条确认日志 ID/消息。
- 本轮 Client/Forward 快速负载分别观察到 562 / 942 次缓存拒绝，第三路 49 次扫描预算拒绝、0 次缓存拒绝。故意停机/配置未应用期间的连接错误与 503 单独计数，其他错误不容忍。
- 组合 health/capacity 探测最大 44 ms，仅为本机样本，不是生产 SLO。五节点快照预留峰值最高 17,179,059 字节，小于 64 MiB 总预算；闲置时精确收敛到每节点唯一已发布快照的文件大小。
- 停止并回收负载任务，等待真实 TTL 后 Client/Forward 缓存归零，原主体可重新查询。运行中及干净退出后的 scratch 都为空，generation 数为 1；所有节点干净退出。

相关 Rust 回归：`/tmp/klog-membership-regressions/result.json` 初轮 183 passed / 1 failed（诊断措辞不再包含 `confirmed quorum`，拒绝行为正常）；修正措辞后 `/tmp/klog-membership-full-7/result.json` 的四项 recovery 回归及两个新场景全部通过。原有通过项包含 library 132、daemon 31、control-plane 3、membership 4、runtime-health 3、query-budget 1、business-history 6；没有以重跑删除初轮失败记录。

`/tmp/klog-membership-python.log`：72 项 Python 测试通过，包含成功场景白名单诊断保留、凭据清理和失败现场保留。`cargo fmt --check` 与两个 package 的 `cargo clippy --all-targets --offline` 通过，只有原有告警；日志分别为 `/tmp/klog-membership-fmt-final.log`、`/tmp/klog-membership-clippy-final.log`。`git diff --check` 通过。

## 夹具调整与证据边界

开发过程的失败与未执行记录均保留在 `/tmp/klog-membership-*` 及 `src/target/klog-validation/membership-pressure-final*`：

- 初始选主等待只比较各节点的 current_leader，可能接受停机 Leader 的陈旧视图；新场景还要求实际 Leader 状态和新任期。
- 限速从离线恢复阶段开始，并在确认快照安装后解除，避免连普通大批次 AppendEntries 也拖过 50 ms 超时。
- 原启动探针默认查询多条记录，在小扫描预算下被正确拒绝；改成 limit=1。
- 成员列表已可见不等于已应用，最终回读先等 applied 和 local_ready。
- 快照预算原本就包含已发布快照，断言应扣除这一真实常驻量，不能错误要求总 reserved_bytes 为零；额外临时文件和旧 generation 必须为零。

未执行整仓构建、系统集成、跨 VM 或小时级长跑。本场景覆盖三到五 voter 扩容中断；后续可扩展缩容/替换的中断组合、管理员并发请求排队/取消，以及快照写入/解包/fsync 与成员变化的存储故障交叉。实现、命令与完整范围见 `design/klog/membership-pressure.md` 和 `design/klog/recovery.md`。
