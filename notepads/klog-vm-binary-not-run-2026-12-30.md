# 两次 VM soak 未执行的排查与处理

## 提交与结论

按用户要求先将 retention/GC 与快照恢复交叉测试提交到 `feature/klog`：`753024a7a`（Add retention and GC recovery cross-validation）。提交前核对上一轮最终验证报告的源码摘要，当前源码全部一致；已有 fmt/clippy 和相关回归通过。没有推送或提 PR。

`src/target/klog-validation/vm-30431317cf32`、`vm-bdef3ffe07ed` 两次都是 `vm-soak` 的二进制一致性前提不满足：

```
KLOG_TEST_NOT_RUN: VM 1 binary differs from the current build; rerun prepare_vm_drills.py
```

两次本机构建均通过，随后在创建远端 run/造数之前返回。`acknowledged_entries_verified=0`、`events=[]`，没有负载或资源 measurements。第二次子入口总耗时约 3.607 秒，其中实际 Rust 测试约 0.309 秒。外层 `validation_executed=true` 表示调用过子验证入口，不代表已经开始造数或小时负载。不能用这两份结果判断快照修复效果、OOM 或长期内存增长。

## 现场核查

只读核查发现三个 VM（104/105/106）都没有 active-run，daemon inactive，APT 两个 timer 均 active；不存在需要清理的悬挂长任务。三个 VM 与本地 lab staging 的部署摘要均为：

```
5852fddf3af011c5eba894b9e5814040181be135073899bf6c973ab9a5377901
```

本机验证报告选中的 `klog_daemon` 与 `src/target/debug/klog_daemon` 是同一个 inode，排除了准备脚本拿错本地二进制路径。按同一 strip 方式处理后的当前构建摘要为：

```
2bf4f58dc2cb97fded637b24390affee8fe6ddddc58eb1d98c9c087e8fac3d3b
```

因此原因是 VM 未同步当前构建。旧长跑手册只列出资源预检与运行，漏掉了服务修改后应重新构建并 prepare 的步骤；外层报告只显示 not_run，没有把子报告的原因展开，增加了定位成本。

## 已处理

- 为 VM 测试的二进制检查补充逐节点 expected/actual 摘要事件，并在错误中打印摘要。
- 统一 runner 先从 `KLOG_VM_RESULT` 提取实际错误，再截断摘要，避免长事件列表淹没关键原因。
- VM 外层报告新增 `validation_issues`，终端显示相同原因，保留 not_run/failed 的原有判定。
- `--preflight-only` 明确标记只做客体/资源检查，二进制一致性要由测试启动阶段检查；不把它描述成全部前提已经验证。
- 更新长跑、故障演练和分层验证手册，补齐“同范围构建→prepare 同步三 VM→预检→运行”的顺序。

已以验证入口同样的 package 选择执行 `cargo test --offline --manifest-path src/Cargo.toml -p klog -p klog_daemon --no-run`。随后使用已有 `prepare_vm_drills.py` 刷新专用实验环境和二进制，三个 VM 回读均为当前摘要 `2bf4f58d…3d3b`，没有删除历史 run 数据，也没有启动负载或重启 VM。准备输出保存在 `/tmp/klog-vm-sync-prepare.log`。

之后执行 500000 seed、3600 秒、10 次/秒参数的只读准入：`src/target/klog-validation/vm-binary-refresh-preflight-753024a7a/result.json` 为 `preflight_passed`、`validation_executed=false`。三个节点均无 active-run；可用内存约 1541/1607/1592 MiB，独立数据卷余量约 24.36/26.82/25.27 GiB。二进制一致性由前一步 prepare 回读单独证明；该预检本身仍正确标注未执行二进制检查。

## 验证与边界

Python 工具回归 72 项通过，包含结构化错误提取、摘要上限、外层报告及终端透传、预检不启动/清理远端 run 或暂停 timer。`cargo clippy -p klog_daemon --test cross_vm --offline` 退出 0，仍有公共夹具已有 warning；相关 Rust 格式检查、完整 klog/klog_daemon 测试构建和 `git diff --check` 通过。此处测试构建不计作实际 Rust 用例执行。

本轮未启动新的小时长跑、50 万条追赶或 VM 故障注入；由操作者按 [长跑手册](../design/klog/scale-soak.md) 重新执行。两份原始未执行报告保持原样。没有修改服务逻辑、生产协议/持久格式、第三方依赖或系统发布配置；新增诊断和手册改动留在工作区，尚未提交。对外文档和 Agent 分发手册不描述这些专用测试入口，无需联动修改。
