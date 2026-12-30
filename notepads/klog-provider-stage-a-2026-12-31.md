# klog 阶段 A：最小 provider 接口与本机验证

日期：2026-12-31。分支：`feature/klog`。接口与生命周期设计已提交为 `4959f8762`；本记录对应其后的阶段 A 实现。本轮没有推送、PR、系统部署或 VM 操作。

## 实现范围

- `src/kernel/klog/src/providers/` 定义 `CredentialProvider` / `CredentialLease`、`TrustProvider` / `TrustSnapshot` 和 `PeerTransport`，由 `KLogRequestClient` 在实例内装配。保留 `KLogSigner` 的 PEM / did:dev 静态实现及 HTTP 传输。
- Raft、业务转发、JSON-RPC、管理、自动加入及健康探测接入实例级客户端。信任快照原子发布，拒绝作用域变化、旧 revision 和已过期更新；刷新不清空实例的重放索引。
- 凭据获取与签名纳入 deadline；身份不符或 lease 过期时不发送，供应故障保留可重试错误，传输层不自行重发成员写入。静态 `auth::send_request` 保留调用方 reqwest client 的原有超时设置。
- 未新增依赖、协议字段、配置字段、持久格式或安装映射。`doc/zh_CN/` 现有“klog 未随系统安装”的说明仍准确，未改变系统 CLI、SDK、前端和操作 skill。

## 验证结果

- 最终完整 CI：`src/target/klog-validation/provider-a-commit-ci-final-20261231/result.json`；273 passed / 0 failed / 0 not_run；SHA-256 `de074ed1fa915cc3a3c29eeed1e1e90c43f8a727e0b93f5fe66116389220c274`。
- 构建、全部测试清单映射、doctest 通过；Python 判定回归 114 项通过。新增 provider 回归 12 项及恢复夹具边界测试通过。
- 实际覆盖管理与成员、CAS/幂等/分页、业务历史、快照/恢复、retention/GC、容量治理、成员压力和缩容/替换中断。`unit-vm-*` 是本机判定夹具，不是 VM 验收。
- Rust 格式、Git 差异空白和改动文档相对链接检查通过；未执行完整 BuckyOS workspace 测试、整机构建、系统 DV 或 VM 操作。
- 之前的 `provider-a-verified-20261231`（269/1）、`provider-a-commit-ci-20261231` 和 `provider-a-commit-ci-fixed-20261231`（270/2）失败报告保持原样，未改写判定。

## 完整 CI 暴露的恢复夹具边界

业务历史夹具在恢复后一次强读遇到 LeaderUnavailable；现最多 5 次、15 秒内观察恢复，总历史仍不超过检查器的 20 次调用上限。retention 交叉夹具重试旧去重锚点时也遇到该错误；现只重试明确瞬态错误，保持请求不变，并受原锚点安全 TTL 和 15 秒预算双重限制，成功仍必须返回原 ID。

后续完整 CI 中，低磁盘与 retention 交叉场景的清理提交遇到 503；低磁盘日志明确显示观察 Leader 3 后，写入被告知当前 Leader 2。前者保持原 CAS 条件重新定位 Leader，重复结果通过目标和清理计数确认；后者在固定 20 秒预算内对已知节点强读清理目标，只对原 expected_target 提交同一目标，目标已生效则等待收敛，其他水位立即失败。产品传输没有增加自动重发。

定向复验 `provider-a-retention-fix-20261231` 的 11 项通过，随后再次完整执行 CI，得到上述最终 273 项通过的报告。

## 容量夹具的瞬时失败与复验

`retention_resumes_after_leader_loss_and_reports_removed_ranges` 在已清理 131 条记录后，经 Follower 重试旧业务请求 `capacity-1` 时遇到 3 秒超时；RPC 编号 3 是恢复后新客户端的编号，并非 seed 的第三条记录。节点日志同时出现 Leader 的 term 变化。原失败现场完整保留；这些证据不能单独证明选举波动由 provider 引入，也不能作为数据损坏证据。

原夹具在恢复后的两次 append 上要求一次成功，与 API 允许选主期间返回可重试故障的契约不一致。现只对这两次操作使用 15 秒总预算，在同一主体、同一请求 ID 和内容下重试 Timeout / Unavailable / NotLeader / LeaderUnavailable，并保留错误输出。其他错误或持续不收敛仍失败。继续验证旧请求返回原 ID，并新增强读断言：清理后的历史只剩一条新日志，没有复活旧记录或产生重复写入。产品 provider 没有增加自动重试。

之后仅调整 `tests/capacity.rs`，三轮独立重跑整个容量场景，各自通过全部 3 个用例；其他产品源码与上述统一报告一致。以下为当时的三轮复验；其后完整 CI 结果见上节：

- `src/target/klog-validation/provider-a-capacity-1-20261231/result.json`：3 passed；SHA-256 `7488fed5a1257e502028e9ca8dc3adc8ef81c1e4e4ea2c37576f0f90b1ac0a86`。
- `src/target/klog-validation/provider-a-capacity-2-20261231/result.json`：3 passed；SHA-256 `4874d7031c0d2b1bbc34fe84c7d6787f4034f8486786e1232c212466aa13f570`。
- `src/target/klog-validation/provider-a-capacity-3-20261231/result.json`：3 passed；SHA-256 `b5da61b77dcd9ceb87350057390e2297e9d1f398023f071f2e0911870a045594`。

复现命令，在仓库根目录运行，使用新的输出目录：

```bash
CARGO_INCREMENTAL=0 CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6 \
  uv run --no-project --offline python src/kernel/klog_daemon/tools/run_validation.py \
  --suite ci --output src/target/klog-validation/provider-a-local --timeout 240
```

## 验证边界

系统命名 DID / 身份权威链、凭据轮换、Gateway 双向安全通道、PeerContext、生产 profile 和部署编排尚未实现。HTTP 实现不提供系统双向身份保证；当前信任 revision 也不代表跨重启防回退。

本轮未执行完整 BuckyOS 构建、系统 DV 或新的跨 VM 演练。用户提供的 [50 万条与一小时长跑核对](klog-vm-soak-acceptance-2026-12-31.md) 使用旧实现 `afb7e6af5`，不能作为本次 provider 变更的 VM 验收。接口详情与阶段边界见 [接口契约](../design/klog/integration-contracts.md) 和 [生命周期](../design/klog/system-lifecycle.md)。
