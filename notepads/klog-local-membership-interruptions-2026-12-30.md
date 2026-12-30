# 本机缩容、替换中断与成员长跑验收

基线为 `feature/klog` 的 `7782084310559faa14a549a4c17b68546e7049f6`；本轮改动未提交、未推送、未提 PR。只使用本机 loopback 和仓库 target 内的隔离状态目录，没有连接、prepare 或占用三台正在执行用户长跑的 VM。

## 交付范围

- 五到三 voter 缩容、三到三 voter 替换，分别保留/移出发起时的 Leader，共四个组合。同一组数据目录重复使用，指定节点按故障步骤重启。
- 观察相同 joint 已复制且未应用后重启 Follower、终止 Leader；恢复双侧 quorum，验证新任期、同版本 joint 提交。
- 强制 purge 超过旧 Leader 持有的位置，再恢复该节点，要求新快照和应用位置追平。新侧单独多数的反例保留在线 Leader，避免将 Follower 诊断当作 quorum 证明。
- 陈旧 HTTP/CLI 计划、改变既定 joint 目标、重复应用旧版本均拒绝。移出的 voter 停机后由目标组重新选主，旧节点重启不自动晋升。
- Leader 强读、五副本应用门槛和本地逐条回读；退出后重开五份 RocksDB，完整核对确认日志、成员集合/版本与 applied 下界。
- 复用查询和 Client/Forward 缓存压力，按真实 TTL 检查所有副本的缓存释放，再核对快照预算、scratch、generation 与干净退出。
- `local-membership-soak` 显式选择 ignored 场景，时长 300–86400 秒；按分钟循环成员组合并在间隔持续查询压力。报告检查组合、时长、历史条数、资源与逐轮 JSONL 证据，短测试不算小时级通过。命令见 `design/klog/membership-pressure.md`。

本机成员长跑没有推进 retention；持续写/消费/清理与真实 TTL GC 的独立入口仍为 `local-cleanup-soak`。没有实现多管理员请求排队/取消交叉，也没有替代新设备身份供应、跨机时延或独立物理故障域验收。

## 实际发现与修复

在 `local-membership-transitions-7` 的第二轮缩容中断中，节点重启补建快照失败：`Inspect database file size: No such file or directory (os error 2)`。活动 RocksDB 文件枚举和读取 metadata 之间存在后台文件清理窗口，mutation 锁不会阻止 RocksDB 后台删除文件。

修复只允许活动源目录预估阶段忽略枚举后消失的文件，目录遍历及其他 metadata 错误仍失败。冻结 checkpoint/归档/恢复的文件检查不变，实际字节与共享空间预算检查不变。确定性测试先保留 DirEntry 再删除文件，在原逻辑上失败；另向 metadata 读取注入权限、IO 和路径类型错误，保证不会吞掉这些失败。未改落盘格式、协议、共享类型或依赖。

还确认 OpenRaft 0.9.26 下 `retain=true` 移出 voter 集的节点可以继续担任 Leader。测试将投票资格、进程角色、实际新选主分开检查，运维边界补入 `design/klog/recovery.md`。多轮复用的认证缓存也可能仍是满的；每轮要求新缓存拒绝和独立主体的新扫描拒绝，最终才单独判定 TTL 清理。

## 验收结果

统一最终报告：`src/target/klog-validation/local-membership-final/result.json`，6 个场景 passed，0 failed，0 not_run。报告中的源码哈希与最终 Rust/Python/TOML 文件核对一致。

| 项目 | 实际结果 |
| --- | --- |
| 原扩容与压力组合 | 通过，保留真实接收阶段的快照/查询/缓存重叠断言 |
| 新短矩阵 | 四种组合各一轮，约 68.50 秒观测，176 条确认记录，五副本重开/释放通过 |
| 本机有界成员长跑 | 请求 300 秒，实际观测 301.44 秒，5 轮，组合计数 `[2,1,1,1]`，208 条确认记录，五副本重开/释放通过 |
| 长跑阶段资源采样 | 单节点最大采样 RSS 49.45 MiB、数据目录实际占用 3.16 MiB；不含诊断日志，不是连续峰值或长期平台证明 |
| klog 库 | 136/136 通过，含快照预估正反例；日志 `local-membership-klog-lib-final.log` |
| Python 工具 | 77/77 通过，含缺组合、缺阶段证据、时长不足、历史不完整和资源越界反例 |
| 格式与静态检查 | cargo fmt --check、cargo clippy -p klog -p klog_daemon --tests 通过；clippy 有既有警告，本轮新增文件无新增提示 |

最后两项检查日志为 `src/target/klog-validation/local-membership-fmt.log`、`local-membership-clippy-final.log`。确定性修复前失败为 `snapshot-estimate-before-fix.log`。早期矩阵失败与夹具修正记录保留在 `local-membership-transitions-1` 至 `-9`，没有覆盖或删除失败现场；`-7` 保留实际重启故障，`-9` 是修正后第一次四组合完整通过。

这是小状态本机验证；约 49 MiB 的采样不能与 50 万条 VM 的约 2 GiB 内存现象直接比较。小时/24 小时成员长跑、跨 VM 组合、独立物理故障域和正式系统集成仍未在本轮执行。没有运行整仓 cargo test、完整 buckyos-build.py 或依赖激活 Zone 的 DV。

本轮重新构建的是本机测试产物；新的文件预估修复尚未同步到三台 VM。用户当前长跑应按其报告记录的二进制和配置单独分析，不计为本轮修复的跨 VM 验收。

## 维护入口

- `src/kernel/klog_daemon/tests/membership_pressure/transitions.rs`
- `src/kernel/klog_daemon/tests/membership_pressure.rs`、`membership_pressure/support.rs`
- `src/kernel/klog/src/state_store/rocksdb.rs`
- `src/kernel/klog_daemon/tools/run_validation.py`、`tools/tests/test_membership_report.py`、`validation.toml`
- `design/klog/membership-pressure.md`、`recovery.md`、`snapshot-streaming.md`、`test-coverage.md`

对外中文架构/存储文档仍将 klog 标为未接入系统；本轮未改其接口或系统集成事实，SDK 与内置运维 skill 不受影响。
