# klog P2 恢复运维与故障验证实施记录

工作目录 `/home/bucky/work/buckyos-klog`，分支 `feature/klog`。本轮首先按授权提交上一批快照临时空间与阻塞 IO 改动：`871edb1a5 Isolate klog storage IO and harden snapshot recovery`。没有推送、PR 或真实节点操作；本轮新增恢复运维改动留在工作区。

## 交付

- 新增 admin 专用 recovery 诊断，展示完整 voter groups/quorum、成员版本、复制位置和自动/监督/管理员职责。Leader quorum 采用限时线性一致探测，独立于低磁盘写入背压；Follower 只提供可能落后的本地观察。
- 既有 daemon 二进制增加 admin 子命令，使用单独操作者配置；status、晋升、替换、learner 清理。默认只输出计划，写入必须显式 apply 和成员版本，目标由当前 voters 增量构造并保留其他成员，替换后的旧 voter 暂保留为 learner。无 quorum 或 joint 未完成时拒绝产生可执行变更计划。
- remove/promote-learner 支持可选版本前置条件，原调用仍可读；CLI 晋升/替换复用原 change-membership CAS。成员请求日志记录认证主体、签名请求 ID、URI 与结果，不记录私钥或 token。
- 写请求不自动重试；实际提交后丢响应的回归确认只发一次 POST，再从状态确认完成。旧 learner 重启不依据旧 voter 配置自动晋升；损坏节点以新 ID learner 追平后替换。
- 本机真实 TCP 链路全分区及恢复：进程保持、无 quorum 写失败、恢复后自动选主追平、身份/成员版本不变、业务幂等重试收敛。新副本本地读取验证数据，不用转发查询冒充追平。

## 自动化结论

普通用户无需参与。通信恢复后的选主/复制/快照自动完成；进程重启需要外部 supervisor，当前尚未接入 node-daemon。节点永久损坏、成员意图确认和灾备的数据取舍需要管理员或明确授权的控制面策略。当前没有自动替换策略引擎、force-bootstrap 或备份新集群导入工具。

历史备份回滚会回退任期/投票，不能直接覆盖现役节点并以旧 ID 重入。设计文档区分停机原目录迁移、现役 quorum 下新节点重建和永久 quorum 丢失，记录一致冻结集合的保存要求；完整灾备校验/导入及演练仍在 TODO。

## 联动范围

入口：`src/kernel/klog/src/recovery.rs`、`network/server.rs`、`auth.rs`、`src/kernel/klog_daemon/src/admin.rs` / `main.rs`，回归在 daemon 的 `tests/recovery.rs` 和既有 common/test_support。

没有新增第三方依赖；没有新增或修改落盘结构，内部网络/持久/快照格式仍为 4，identity 仍为 1，因此无需新增 Node Updater reader。管理 HTTP 新增只读端点及可选参数；未改变业务 RPC、buckyos-api、SDK 或前端。

检查 `doc/zh_CN/architecture-layers.md`、`kernel-storage.md`、`reuse-for-services.md`，内容只描述 klog 未接入/未随系统安装，仍与当前一致；SDK 和 cmd_skills 没有 klog 操作入口。构建清单、rootfs 和 scheduler 没有 klog 安装/托管入口，本轮保持这个边界。更新模块 readme、内部控制面设计、恢复设计、P2 复核与 TODO。

## 验证

离线环境使用 `CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6`，规避现有 GCC15/RocksDB 编译兼容问题，不改依赖。

- 最终 `cargo test -p klog -p klog_daemon --offline -- --test-threads=1`：170 passed、0 failed、0 ignored（库 98、daemon 单测 30、集成 42），日志 `/tmp/klog-recovery-full-final.log`。
- 新增 4 项恢复集成测试和 1 项命令参数单测；定向恢复集成 4 项也全部通过，日志 `/tmp/klog-recovery-targeted-final.log`。
- `cargo fmt -p klog -p klog_daemon --check`、all-target clippy、`git diff --check` 通过；33 处文档相对链接全部有效。clippy 日志 `/tmp/klog-recovery-clippy-final.log`，与上一批最终日志相比无新增告警类别，保留原有告警。
- 初次集成验证修正了测试夹具的 TOML 表达式/新增参数编译问题，以及将仍保留的 learner 误当作应为空的测试预期；后续补齐增量晋升版本保护后再跑最终完整验证，没有未解决失败。

未执行完整 workspace 测试、buckyos-build.py、真实 Zone DV、跨机器不对称分区/延迟/丢包、真实 ENOSPC、凭据轮换、灾备导入和长期容量压测。本机 TCP 中断不等同于内核级丢包模拟。审计日志/CLI 输出尚需系统采集存档，不是独立持久不可篡改账本。
