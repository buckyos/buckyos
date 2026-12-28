# klog P2 验证入口与判定实施记录

工作目录 `/home/bucky/work/buckyos-klog`，分支 `feature/klog`，本轮基于恢复运维提交 `b6f32aa89` 开发。新增改动未提交、未推送、未创建 PR，未操作真实 Zone。

## 交付与发现

- 增加标准库 Python 入口和 TOML 场景清单：从 Cargo 产物与 libtest 实际枚举用例，逐例隔离进程组和临时目录，记录通过、失败、未执行。空筛选、ignored、环境前提不满足与待实现演练不能得到成功退出码；中断时保留当前及尚未开始的项目。
- 移除库网络/RPC 与 daemon 测试的静默跳过。夹具在 `KLOG_TEST_KEEP_DATA=1` 时保留配置、测试私钥、数据和日志；统一入口只在确认通过后清理数据库与私钥，保留诊断摘要。超时清理用例的进程组。
- 压测使用固定直方图及有界 ID 样本，统计包含失败耗时并标明估算/覆盖范围。预热和测量分离 request ID。副本检查改为本地读，要求全部预期存活节点覆盖成功 append 的最大 ID；停止流量后有界等待收敛。故障恢复仅统计故障确认后新发起的写。
- 首次严格切主验收发现 RPC 发送断连被映射为 `Internal`。修正为传输失败 `Unavailable` / 超时 `Timeout`，保留非法响应与构造/签名错误为 `Internal`；新增三项客户端回归，没有把 `Internal` 加入允许列表。

完整契约和分层边界见 [验证设计](../design/klog/validation.md)。本轮没有新增依赖，没有修改服务持久/网络格式，仍为内部格式 4、identity 1；验证报告单独声明 schema 1。`buckyos-api`、SDK、前端和安装配置没有新增消费者，构建清单与 scheduler 接入状态不变。检查 `doc/zh_CN/architecture-layers.md` 及 SDK/cmd_skills，现有正式文档只描述模块未随系统发布，没有对应测试工具操作手册，因此更新模块 readme、内部设计和 TODO 即可。

## 验证证据

环境使用 `CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6`，Cargo 离线。Python 通过 `uv run --no-project --offline` 执行，仅使用标准库；项目级 `uv run --offline` 会要求当前未准备的 devkit 环境，故不作为入口前提。

- 完整入口 `/tmp/klog-validation-full-01/result.json`：180 个记录通过、0 失败、0 未执行。其中 Rust 177 项（库 101、daemon 30、压测统计 4、集成 42），Python 回归集合 1 项（当时 13 个子用例），三节点压测 2 项。
- 最后增加“相同但陈旧的最大 ID 不通过”判定及回归后，`/tmp/klog-validation-final-targeted/result.json` 的 7 项记录全部通过：统计 4 项、Python 集合 1 项（14 个子用例）、正常/切主压测 2 项。三节点切主的全部成功 append 最大 ID 与两个存活节点本地最大 ID 相同；实际样本截断仍明确标记。
- `/tmp/klog-validation-empty-filter/result.json` 和 `/tmp/klog-validation-planned-not-run/result.json` 均为 `not_run`，真实入口退出码 2。
- `/tmp/klog-validation-negative-fixture/result.json`：使用 `/bin/false` 作为隔离 daemon 替身，真实集成夹具失败，配置、测试私钥、daemon 日志和进程记录全部保留。最初失败的切主压测 `/tmp/klog-validation-smoke-01/` 也仍保留 RocksDB WAL、身份和凭据，没有被后续成功覆盖。
- `cargo fmt -p klog -p klog_daemon --check`、all-target clippy、`git diff --check` 通过。clippy 日志 `/tmp/klog-validation-clippy-final.log`；本轮新增的一处条件嵌套告警已修正，原有告警保留。25 处模块文档相对链接检查通过。

完整入口之后只修改了压测观察与入口判定，已定向复跑；最终 Clippy 条件合并是等价变更并通过编译。未重复完整 workspace 测试，未运行 `buckyos-build.py` 或真实系统 DV。当前不是性能基线；跨机独立故障域、不对称网络、真实 ENOSPC、凭据轮换、灾备导入和容量长跑仍未验收。CI 仍执行现有 workspace Cargo 测试，新入口尚未接入持续验证任务。
