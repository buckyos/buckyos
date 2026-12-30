# klog 分层验证入口与结果契约

当前入口覆盖本机隔离测试和显式选择的专用跨 VM 演练，不依赖已激活的 Zone，也不操作 `/opt/buckyos`。klog 尚未接入安装清单和 node-daemon/scheduler；本机多进程结果不能当作多 OOD 验收。

## 场景清单与分层

可执行清单是 `src/kernel/klog_daemon/validation.toml`，`--list` 显示场景 ID、层级和断言。统一入口从 Cargo 的 JSON 产物发现测试程序，再从 libtest 枚举实际用例；构建后枚举全部 target 的实际用例及 ignored 集合，检查每例都有场景映射或 `[[excluded_test]]` 的精确用例名及非空排除理由。未登记 target、无映射用例、失效 glob/排除项、重复排除、排除与映射冲突、失效 `covered_by` 引用均失败；映射到 ignored 用例的场景必须显式 `run_ignored=true`。新增到不带筛选的 target 的用例默认自动纳入，带 glob 的 target 不允许静默遗漏新例。详细清单写入 `inventory.json`；带 `case` 的场景先按清单的 glob 限定用例，应用可选 `exclude_cases` 后再与用户 `--case` 求交，空结果仍是未执行。库默认层明确排除需要特权镜像的 `storage_device`，由独立手动场景负责，不静默算作通过。跨 VM 的恢复、网络、存储与大状态场景共享 target，各自只运行明确指定的一例；不依赖 VM 的历史判定回归单独归入 unit。

| 层级 | 当前范围 | 结果能说明什么 |
| --- | --- | --- |
| `unit` | 库、daemon、压测统计及 Python 入口回归 | 原子性、确定性 GC、协议边界、统计和判定逻辑；部分用例仍需 loopback |
| `cluster` | 独立 daemon 进程、临时凭据和数据目录 | 本机 bootstrap、成员变更、认证、切主、重启、快照、容量、恢复流程；具体断言见清单与测试源码 |
| `bench` | 三节点短跑、一次 kill-Leader 后继续写 | 流量确实执行、错误分类、存活副本局部观察和切主后新写恢复；不是性能基线或全历史正确性证明 |
| `resource` | 显式选择的 2 万/10 万/50 万条状态库查询、快照与恢复基线 | Linux RSS/目录空间采样及逐项恢复比对；不包含 Raft/网络成本，见 [查询资源设计](query-resources.md) |
| `storage` | 预留后中途错误矩阵、128 MiB ext4 写满、独立状态 SST EIO | 确定性阶段错误与真实设备错误分别计证；原 ENOSPC 覆盖多数派，状态 EIO 覆盖存储层恢复与 purge 屏障；见 [故障演练](fault-drills.md) |
| `vm` | 三台专用 VM 的认证隧道、崩溃、重启、对称分区及 Raft 转发段 netem、隔离卷只读/EIO/多位置 ENOSPC、2 万/10 万/50 万档、连续离线/安装中断及参数化长跑入口 | 全部确认日志与 meta/CAS 历史恢复、原身份/幂等校验和资源/延迟实测；不代表物理宿主或系统多 OOD 验收 |
| `planned` | 多 OOD、灾备导入 | 尚无完整可执行场景；显式选择时返回 `not_run`，不会通过 |

已补本机独立参考模型、实际 RocksDB 存储组合与有界业务历史判定，运行/重放及范围见 [模型与历史验证](model-history.md)。已补 retention/快照交叉场景；成员变更与控制面压力见 [成员交叉验证](membership-pressure.md)，独立故障域演练仍待安排，再设置容量长跑的吞吐、P99、积压和恢复时间门槛。2 万/10 万条跨 VM 已有全内容与 CAS 历史记录，50 万与长跑入口已建立，完整 50 万及小时级验收待操作者执行，见 [大状态基线](vm-large-state.md) 和 [长跑手册](scale-soak.md)。这些固定历史不能代替任意并发历史验证。覆盖边界、独立判定与下一批测试顺序见 [覆盖审查](test-coverage.md)。真实 Follower 磁盘满已有专用隔离入口；跨 VM 已覆盖 WAL 只读启动拒绝、EIO 和多位置 ENOSPC，具体范围见故障演练；灾备验收需等一致备份校验与导入工具完成。当前清单不伪造这些能力。

## 入口

在仓库根目录运行，要求 POSIX、Rust/Cargo 和 Python 3.12+。Python 入口仅使用标准库，`--no-project` 避免仅运行验证时解析整个 devkit 环境。Cargo 默认离线，首次准备依赖时可显式加 `--online`。

```bash
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_validation.py --list
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_validation.py --suite all
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_validation.py --suite cluster
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_validation.py --scenario cluster-recovery
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_validation.py --scenario unit-library --case '*request_id*'
```

`--scenario` 可以重复，显式场景选择优先于 `--suite`。`--case` 是区分大小写的 glob；每个选中场景匹配到零条用例时，该场景计为未执行。`all` 包含常规已实现层级，不包含 `planned` 或标记 `manual=true` 的资源基线、磁盘故障、跨 VM 场景；`--suite resource` 显式执行资源基线。确定性矩阵可单独选择 `storage-midflight`，默认库测试也执行它；手动别名避免默认重复。真实磁盘故障通过 `tools/run_storage_faults.py --run`（ENOSPC）或 `--fault eio --run`（状态 SST EIO）执行，直接选择 `storage-enospc` / `storage-eio-state` 而未提供隔离挂载证明返回未执行。跨 VM 使用 `tools/run_vm_drills.py --inventory ...`；默认恢复场景，增加 `--scenario cross-vm-network` 选择非对称/延迟/丢包与 watchdog 自动撤销场景，`vm-readonly-*`、`vm-eio-*`、`vm-enospc-*` 选择隔离存储矩阵，`vm-large-state-20k` / `vm-large-state-100k` / `vm-large-state-500k` 选择大状态追赶与重复重建判定，`vm-offline-cycles` / `vm-install-interrupt-cycles` 选择三轮恢复，`vm-soak` 选择参数化持续负载，准备条件、权限及远端清理见 [故障演练](fault-drills.md)。报告同时列出未选择的场景。筛选后的通过只针对选择范围。

本机 GCC 15 编译 RocksDB 8.10 需要在命令前设置 `CXXFLAGS='-include cstdint'`，可配合 `CARGO_BUILD_JOBS=6`。这是现有编译环境约束，不改变依赖。

默认每例 180 秒、构建 1800 秒，可用 `--timeout` / `--build-timeout` 调整。构建和每例主命令的日志分别设 64 MiB 检查阈值，超限失败；这不是 daemon 日志和数据库的总磁盘配额。入口逐例运行，每个用例有独立进程组；正常结束、失败、超时、Ctrl-C 或 SIGTERM 后清理自己创建的子进程组。

日常开发仍可在 `src/` 使用 `cargo test -p klog -p klog_daemon -- --test-threads=1`。正式留证使用统一入口，直接 Cargo 不提供下面的汇总、每例目录及清理契约。CI 的 klog 范围使用下面的统一入口；日常 Cargo 命令本身仍不执行 Python 判定回归或生成统一报告。

## 持续验证门禁

`.github/workflows/dev-tests.yml` 的 `quick-unit-tests` 在相关 PR 上运行 `--suite ci --online --timeout 360`，选择所有非手动的 unit/cluster 场景，包含独立参考模型、业务历史检查、清理恢复与成员交叉短测。workspace Cargo 命令排除 `klog` / `klog_daemon` 两个 package，由统一入口逐例执行；入口另运行这两个包的 doctest，避免迁移门禁时遗漏文档示例。当前没有 doctest 示例时只记录阶段成功，不增加通过用例数。CI 显式使用 360 秒单例上限，与既有缩容/替换四组合手册一致；其他入口仍默认 180 秒。`workflow_dispatch` 的既有 `run_unit_tests=false` 仍可显式跳过整个 quick job。

本机可复现同一选择范围，默认离线：

```bash
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6 uv run --no-project --offline python src/kernel/klog_daemon/tools/run_validation.py --suite ci --timeout 360
```

清单审核检查全部 Rust 用例，包含手动 VM、真实磁盘故障与长跑，但只枚举、不启动这些场景。它们有映射不代表已执行。两个 `cross_vm` 直方图副本通过精确排除理由与 `covered_by` 关联到 `unit-benchmark` 原始用例；引用对象必须存在且有可执行映射。`exclude_cases` 排除的用例也必须在别处映射或有全局排除理由。

Python 回归先以 unittest 发现全部 `tools/tests/test_*.py`，记录完整用例名；随后执行数必须等于发现数，空集合、导入失败、skipped、expected-failure 或失败都不能通过。构建失败后仍执行 Python 回归，整体结果保持失败。

CI 无论测试成功或失败都发布 `ci/summary.md` 并归档 `ci/` 白名单目录，归档名含 run ID 与 attempt，报告缺失直接失败。该目录只包含裁剪后的 `result.json`、可用的 `inventory.json` 和摘要；不复制原始错误文本、命令、stdout/stderr、配置、私钥或数据库。完整本机现场仍按原规则保留，CI 私有现场只存在该 runner 内，不自动上传。取消或机器丢失无法保证生成最终报告，不能计为通过。

报告补充 Rust/Cargo/Python 版本、平台、选择范围与超时/在线构建配置；源身份覆盖 klog 源码、场景清单、workspace Cargo.toml/Cargo.lock 及 CI 工作流摘要。该门禁不运行 bench、资源规模基线、VM 或长跑；定时多 seed 和人工晋级仍是独立工作，不因本机门禁通过而自动完成。

## 结果判定

`result.json` 和压测 `benchmark.json` 分别声明 `schema_version=1`；这是验证工具产物格式，与服务持久格式无关。

| 状态 | 判定 | 入口退出码 |
| --- | --- | --- |
| `passed` | 每个所选用例实际执行且通过自己的断言，构建与发现无失败 | 0 |
| `failed` | 断言失败、异常退出、超时、日志超限、构建失败、缺失/不合法报告，或运行被中断 | 1 |
| `not_run` | 空筛选、ignored、已知环境前提不满足、未实现场景或尚未开始 | 2 |

跨 VM 用例失败时，从 `KLOG_VM_RESULT.error` 提取有界错误摘要到 `cases[].reason`，外层 `validation_issues` 同步显示；不因嵌入报告写了 `passed` 而覆盖 Rust harness 的失败。报告缺失、损坏或错误字段类型不对时保留通用失败原因，完整日志留在原现场。

汇总优先级为失败、未执行、通过。构建失败时阶段是失败，依赖它的用例是未执行。Rust 每次精确执行一例，必须看到 `1 passed`；进程退出 0 或 Cargo `--no-run` 成功都不能替代执行证据。Python 必须实际运行非空用例集合且没有 skipped。

loopback 不可用时使用 `KLOG_TEST_NOT_RUN:` 标记；原来静默返回成功的网络/RPC/daemon 测试已改为显式错误。直接 Cargo 因而失败，统一入口将这个已知前提问题识别为未执行。其他异常仍按失败处理。手工磁盘和跨 VM 场景另标记为 ignored，普通 Cargo 不执行；显式场景清单的 `run_ignored=true` 使统一入口运行它，缺少隔离证明仍判为未执行。

报告预先登记所有所选场景；发现用例后登记尚未开始的每例。中断中的用例转为失败，后续项保留未执行。硬杀入口或主机掉电可能只留下 `status=running` 的中间报告，该报告没有完成结论，也不能当作通过；这种情况下不能保证子进程已清理。

压测正常场景要求有成功流量且无失败；故障场景要求实际注入、Leader 改变、注入后新发起的写成功，且只有清单列出的瞬态错误。所有预期存活节点必须通过本地最终一致读报告相同的最大 ID，且不小于本轮全部成功 append 返回的最大 ID；停止负载后最多等待 5 秒收敛。节点缺失不能被其余节点相等掩盖，抽样重复 ID 或未知错误都拒绝通过。

## 压测统计边界

- 每个延迟直方图固定 976 桶，按每个二进制数量级 16 段划分。P50/P95/P99 返回所在桶上界并裁剪到实际最大值，桶宽不超过 6.25%；0–31 微秒精确。均值和最大值使用全部观测，不由抽样估算。
- 总体、每操作延迟包含成功与失败的已完成请求，另有 `failed_latency`。这是闭环客户端请求耗时，不包含发请求前的排队，不能当作固定到达率下的延迟分布。
- 每 worker 只保留前 1024 个成功 append 的 ID，合并最多 65536 个；总观察数、抽样数、截断标志和范围写入报告。总成功 append 的最大 ID 单独累计，不受抽样截断影响。统计内存随配置的 worker 数增加，不随运行时间/请求量无限增长。
- `append_sample_*` 只证明所保留样本的性质；本地最大 ID 一致也不证明内容一致、无空洞或线性一致性。故障场景故意关闭的节点列为不可用，完整集群的 `node_max_log_id_consistent` 保持 false，场景判定检查其余预期存活节点。
- warmup 和正式测量使用不同 request ID，避免预热去重命中冒充写吞吐。故障恢复计时只接纳故障注入后新发起的 append/meta-put 成功，不使用注入前在途请求或读成功。

直接运行 `klog_bench` 输出的是观测报告，进程退出 0 表示测量完成；验收须经过入口中的场景判定。RPC 客户端将发送超时映射为 `Timeout`，断连/传输失败映射为 `Unavailable`，允许业务按幂等约束退避重试；非法响应和本地构造/签名错误仍为 `Internal`，不能因切主而放行。

## 现场保留

默认产物写入 `src/target/klog-validation/<时间>-<随机值>/`；`--output` 可指定一个尚不存在的目录，不覆盖旧现场。入口设置目录私有权限，记录 commit、分支、脏文件列表和 klog 源文件摘要，不采集完整进程环境。

每例包含命令、退出码/耗时、判定原因、stdout/stderr 和可用的 daemon 日志、配置、进程启动记录。通过时留下诊断副本并清理临时数据库与测试私钥；失败、未执行或 `--keep-passed` 时保留 `state/`。跨 VM 大状态外层入口自动设置 `--keep-passed`，保存完整资源与历史证据。测试凭据仅用于临时集群，仍不可把失败目录不加处理地公开上传。

`KLOG_TEST_KEEP_DATA=1` 是夹具保留开关，统一入口自动设置；判定完成后由入口决定清理。直接 Cargo 调用也可设置该变量，但需自行指定/记录 `TMPDIR` 和清理现场。原始失败目录不会因后续重跑成功而删除。

## 对应实现

- `src/kernel/klog_daemon/validation.toml`
- `src/kernel/klog_daemon/tools/run_validation.py`
- `src/kernel/klog_daemon/tools/tests/test_validation.py`、`test_validation_gate.py`
- `.github/workflows/dev-tests.yml`
- `src/kernel/klog_daemon/src/bin/klog_bench.rs`
- `src/kernel/klog_daemon/src/bin/klog_bench/stats.rs`
- `src/kernel/klog_daemon/tests/common/mod.rs`
- `src/kernel/klog/src/rpc/client.rs`
- `src/kernel/klog/src/test/network.rs`

流式快照回归纳入 unit-library 和 cluster-snapshot-io：运行中复用/尾部回放、重启恢复下界补齐、真实 HTTP 大分块/8 MiB body 边界、安装失败并发 purge、取消安装和重启补 purge 的持久化屏障、归档边界、共享预算、取消 IO、发送句柄、同 ID 重试、完整 generation 原子发布及三个真实子进程中断边界；三节点用小预算验证 purge 后快照追赶和容量计量。resource 报告除原有恢复比对和资源样本外，必须具备 source/target 峰值预留、不超过配置上限且完成后释放为零；缺失或泄漏均失败。候选 generation 的采样独立于 `.snapshot-work`，二者不能混用比较。

unit-library 还覆盖 capacity 在安装锁被占用时的真实签名 HTTP 响应、安装取消后原子边界、慢采样超时/取消后不叠加后台任务与显式读取失败。HTTP 用例标记 loopback 前置条件；受限环境无法监听必须计为未执行。跨 VM 大状态报告分别记录容量状态不可用与传输失败，不通过延长 capacity HTTP 超时掩盖安装阻塞。

大状态夹具的 stale/ABA 预期拒绝操作支持瞬态未知结果后的有界重试，但必须强一致确认值及全局 revision 不变，并最终收到明确的 VersionConflict。unit-vm-large-state 覆盖重试前后状态变化、意外成功、读写错误以及仅有未变读结果却没有冲突响应的拒绝判定。


快照构建隔离回归纳入 unit-library：`prepared_snapshot_*` 用确定性暂停验证写入/维护继续推进、捕获边界恢复、取消后的额度与排空、安装串行、预算失败和 generation/根锁引用。cluster-snapshot-io 在真实本机三进程快照追赶中检查 checkpoint/capture/backup/archive/sync/materialize/publish/cleanup 计时日志。完整 50 万追赶与小时长跑仍需操作者执行；本机用例通过不替代跨 VM 验收。

清理恢复回归新增 `unit-cleanup-oracle`、`cluster-retention-recovery`，并扩展 `unit-state-model`。手动 `local-cleanup-soak` 单列 `soak` 层，不由普通 Cargo、all 或 cluster 套件启动；参数、真实 TTL 覆盖及资源判定见 [清理恢复手册](retention-recovery.md)。统一入口保留三个 `cleanup-*` 报告/历史文件白名单，成功时仍删除数据库及测试私钥；清理报告缺失、时间不足、范围不符或副本证据不全均失败。

跨 VM 外层报告通过 `validation_issues` 透出子报告未执行/失败原因，终端同步显示。 `validation_checks` 同时保留成功场景的证据范围；大状态及 soak 必须提供 schema 2 最终报告，阶段进度文件不能使其通过。快照锚点超出 TTL 安全窗口时，较大规模只可报告全量历史/资源及新请求幂等验证通过，终端明确显示 snapshot dedup NOT VERIFIED。2 万场景继续强制旧锚点验证；本机 `cluster-recovered-client-dedup` 检查新序列跨节点重试和不发送过期锚点，见 [大状态判定](vm-large-state.md)。二进制不匹配的错误和阶段事件包含 expected/actual SHA-256；`not_run` 保持未执行，不改成通过。`--preflight-only` 明确报告二进制一致性尚未检查，构建、部署、预检与运行的顺序见 [长跑手册](scale-soak.md)。

成员变化新增 `unit-membership-pressure` 与 `cluster-membership-pressure`，使用五个本机 daemon 和有界查询负载，不连接 VM。成功后仍保留 `membership-events.jsonl`、`membership-report.json`，详见 [成员交叉验证](membership-pressure.md)。

多 seed 定时入口使用相同的执行与结果契约，见 [多 seed 回归](seed-regression.md)。`storage-eio-{archive,publish,receive,stage,extract,generation}` 与对应 `storage-enospc-race-*` 为显式手动场景，正常 CI 仅枚举；由隔离控制器在真实 IO 后注入设备 EIO 或外部填盘竞争，见 [存储演练](fault-drills.md)。
