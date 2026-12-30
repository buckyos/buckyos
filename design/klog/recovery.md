# klog 恢复运维与故障验证

系统控制器、Node Updater 和备份导入的后续职责见 [系统生命周期](system-lifecycle.md)。该文是待实现设计；本手册下述命令与人工介入边界仍按当前独立 daemon 执行。

## 自动恢复的边界

普通用户不需要参与 Raft 恢复。恢复动作分为三类，分类表示职责，不代表已经接入系统运维编排器。

| 场景 | 当前行为 | 谁负责剩余动作 |
| --- | --- | --- |
| 短暂断连、进程暂停、Leader 丢失 | 有多数派时自动选主；连接恢复后自动重传日志或安装快照 | Raft；网络本身的修复由基础设施负责 |
| 原节点携带完整原数据目录重启 | 恢复身份、任期、投票、membership、业务数据和去重结果，自动追赶 | 进程启动由外部 supervisor 负责；klog 目前未接入 node-daemon 托管 |
| 快照接收/发布中断 | 下次启动按 CURRENT_STATE 选择完整库，清理未发布 generation 和已识别暂存文件，依据持久状态重新生成或继续接收 | klog；见 [快照与 IO](snapshot-io.md) |
| 磁盘容量低于阈值 | 暂停增长型写入，保留读取、复制和管理；恢复到高水位后自动开放写入 | 管理员扩容、修复磁盘或批准安全 retention；不自动删除未知用途的数据 |
| 无法确认多数派 | 保留进程、等待原成员和网络恢复；拒绝需要 quorum 的操作 | 自动重试；持续异常需要管理员诊断。一次超时不能证明永久失去 quorum |
| joint 配置提交后原调用方或 Leader 退出 | 按新旧两组 quorum 继续复制；不自动完成原请求的第二步 | 管理员回读当前 Leader，审查并执行带版本的 resume-membership；原 retain 意图未持久化 |
| learner 加入后晋升中断，或节点被降级/移除 | 保留已有 membership，重启不自动重新加入或晋升 | 管理员或已授权控制面确认当前意图后执行带版本检查的操作 |
| 节点永久损坏、换盘、换地址 | 有 quorum 时先加入新 ID 的 learner，追平后替换旧 voter | 管理员选择替换目标；未来系统可依据预授权策略自动执行，当前没有策略引擎 |
| 身份缺失/不匹配、未知格式、存储缺失或损坏 | 拒绝启动或 Fatal 非零退出，保留数据 | 管理员检查与修复；supervisor 应限制重启频率，不能反复清库 |
| 永久失去 quorum、恢复旧备份 | 不自动 bootstrap、回滚身份或缩成单节点 | 管理员确认数据损失边界并隔离旧集群；新集群导入工具尚未实现 |

不将 readiness=false 作为重启命令：分区和低磁盘时重启无法恢复 quorum 或空间。Fatal 与启动失败应告警，是否重试由外部 supervisor 的策略决定。system-config 直接依赖 etcd，klog 恢复不应反过来成为其冷启动前置条件。

当前锁文件使用的 OpenRaft 0.9.26 允许 Leader 在 `retain=true` 移出 voter 集后继续服务；稳定配置的 `voter_groups` 与进程 `server_state` 是不同维度。缩容成功不表示旧 Leader 已退位。计划停止或替换该进程时，应先确认目标 voter 组已应用最终配置且足以形成 quorum；受控停止后确认目标组实际选主，再核验旧节点重启只能按当前成员资格跟随。不能靠固定 sleep 或旧的 `current_leader` 指针判定完成，见 [成员中断组合](membership-pressure.md)。

## 恢复诊断

`GET /klog/admin/recovery` 仅在 admin listener 提供，要求 admin 签名并遵守 loopback 限制。无 quorum 时仍返回 200 的诊断 JSON；200 只表示成功取得诊断，不表示业务可用。业务和节点角色不能通过该接口获得管理权限。

报告包含集群/节点身份、health、membership_version、完整 voter_groups、每组 required_quorums、learners、节点端点和 Leader 的 replication 位置。joint consensus 必须满足每一组的 quorum，不能仅对 voter 并集计算多数派。`health.ready` 保持为空；需要业务 readiness 时使用 `/klog/admin/ready`。

`leader_quorum_confirmed` 只在接收节点是当前 Leader、800 ms 内线性一致屏障成功且前后任期、Leader、membership 不变时为 true。Follower 的报告是可能落后的本地观察，必须查询当前 Leader 才能确认多数派。`quorum_error` 指出未确认的原因。低磁盘可以同时表现为 `health.write_ready=false` 和 `leader_quorum_confirmed=true`，不能将业务背压误报为多数派丢失。这个结果是一个时点的证据，不是未来操作成功保证。

`actions` 给出 code、executor（automatic / supervisor / administrator）和动作说明。它不会执行修复，也不会推断 learner 是中断加入还是有意降级。系统监控可以读取这些字段；告警持续时间、重启退避、替换授权与完整审计存档仍由集成层负责。

## 管理命令

现有 `klog_daemon` 可执行文件增加 `admin` 子命令，不启动服务、不打开节点存储，也不使用 daemon 的 `KLOG_CONFIG_FILE`。无参数启动 daemon 的方式不变；未知命令行参数报错。命令显式指定管理端点和接收 node_id，不自动跟随重定向或切换到响应中的其他地址。

单独保存 operator.toml；私钥路径可相对配置文件解析。操作者 DID 必须在各节点信任表中获授 admin，不能复用仅有 node 角色的身份。该配置仅为运维客户端输入，不是新的服务落盘格式。

```toml
endpoint = "http://127.0.0.1:18083"
node_id = 1
cluster_id = "example-cluster-generation-1"
bootstrap_node_id = 1
local_did = "did:dev:<operator-public-key>"
private_key_file = "operator.pem"
```

使用受控本机管理入口或具备双向身份校验的安全隧道；请求签名不验证 HTTP 响应，见 [控制面认证边界](control-plane.md)。示例端口应替换为当前 Leader 的实际 admin 地址。私钥不得放进命令行或日志，文件权限应仅限操作者。

```bash
klog_daemon admin --config operator.toml status
klog_daemon admin --config operator.toml promote --node-id 4
klog_daemon admin --config operator.toml promote --node-id 4 --apply --expected-membership 42
```

变更命令默认只打印 `outcome=plan_only`，包括操作者、端点、成员版本、完整 voter_groups_before/required_quorums_before、变更前后 voters/quorum、移除 voter 的 retained_as_learners、复制进度与需追上的 applied 位置。执行必须同时指定 `--apply` 和计划中的 `--expected-membership`；示例 42 不能照抄。客户端先获取新诊断，版本变化就拒绝；服务端在串行成员锁和线性一致屏障后再次检查版本。计划和复制进度不锁住集群，提交时仍可能因新日志未追平而被拒绝。

晋升通过既有 change-membership 增量构造目标 voters，保留其他成员；只有已追平 learner 可以新增为 voter。新建 learner 继续使用已认证 auto-join 或 add-learner 接口，管理工具不更改节点身份和配置。

## 有 quorum 时替换节点与迁移端点

1. 确认 Leader 能取得 quorum，保留旧目录和故障证据。为替代节点分配未使用的 node_id、设备身份和端点，先更新集群信任配置；当前静态配置需滚动重启，始终保留多数派。不复制旧 voter 数据目录给新 ID。
2. 新节点设置 auto_bootstrap=false、join.target_role=learner，加入现有集群并追平。必须在晋升前达到计划所展示的 applied 位置；服务端会再次验证。
3. 执行替换计划，再带原计划版本执行。替换使用 joint consensus，保留其他 voters；旧 voter 暂时保留为 learner，便于回读和单独清理。

```bash
klog_daemon admin --config operator.toml replace --old-node-id 2 --new-node-id 4
klog_daemon admin --config operator.toml replace --old-node-id 2 --new-node-id 4 --apply --expected-membership 42
klog_daemon admin --config operator.toml status
klog_daemon admin --config operator.toml remove-learner --node-id 2
klog_daemon admin --config operator.toml remove-learner --node-id 2 --apply --expected-membership 44
```

4. 重新确认实际 membership 与新节点本地数据，使用新计划版本删除旧 learner。若替换的是 Leader，管理连接可能失效，需要显式把 operator.toml 指向新的 Leader 再查状态。旧节点的凭据撤销和网络隔离是独立动作；删除 membership 本身不等于从静态信任表撤销 Raft 身份。
5. 端点迁移走相同的新 ID 替换流程。当前不支持原 ID 原地覆盖端点，也不支持通过该命令在无 quorum 时强制改组。

`remove-learner` / `promote-learner` HTTP 接口增加可选 `expected_membership`，旧调用方式仍可读；CLI 总是携带版本。服务端成员请求和响应日志记录已认证主体、签名请求 ID、操作 URI 和 HTTP 状态；成功结果继续记录 Raft 提交位置。CLI 成功输出计划及 `outcome=committed`。这些是操作证据，不是独立持久、不可篡改的审计账本；存档由运维调用方负责。

## 超时与中断后的续接

写请求发送一次，不自动重试。超时或响应丢失时，操作可能已经提交；CLI 非零退出并提示结果未知。先重新执行 status，再根据**实际**状态选择下一步：新 voter 已存在则不重复晋升，替换完成且旧节点为 learner 则进入清理，learner 已不存在则删除已完成。成员版本已变化时生成新计划，不能把旧版本替换成最新值后盲目重放原意图。

如果 status 显示两组 voters、成员版本已应用，而原成员请求已经中断，应先恢复新旧两组所需 quorum，再用当前 Leader 的端点审查续接计划：

```bash
klog_daemon admin --config operator.toml resume-membership
klog_daemon admin --config operator.toml resume-membership --apply --expected-membership 43
klog_daemon admin --config operator.toml status
```

这里的 43 仅为示例，必须使用新计划的版本。默认只输出计划；目标固定为持久 membership 的最后一组 voters，不能借续接修改目标。已稳定、未应用、无 quorum、陈旧版本或不同目标均拒绝。联合配置期间即使 readiness=true，提交仍要求新旧两组各自的多数。不要把旧组的 `quorum_before` 单值当作联合配置的全部约束，使用 `required_quorums_before`。

OpenRaft 的第二步依赖原调用方继续执行；持久 membership 不包含原请求的 retain 选择，因此此处不自动猜测删除意图。CLI 续接统一使用 retain=true，将退出 voter 集合的旧节点保留为 learner；确认结果后用单独的 remove-learner 计划清理。显式 HTTP change-membership 也可续接，但仍需当前版本及相同目标，并由管理员明确 retain 选择。正常选主和副本追赶继续自动进行，普通业务用户无需操作。

回归会在真实 remove-learner 已处理后丢弃 HTTP 响应，确认 CLI 只发送一次 POST，并可回读已完成的状态。操作身份和 request_id 的审计帮助关联这类不确定结果。

## 备份与灾备约束

Raft 快照服务于同一集群的副本追赶，不是完整灾备包。快照不能替代 `identity.json`、`raft_log.rocks` 的 vote/commit/purge/log 和 `state_store.rocks` 的一致集合。

当前可采用的保存方式是停止一个节点并阻止 supervisor 重启，确认进程退出和目录独占，然后将 identity、两份完整 RocksDB（含 WAL）和已发布 snapshots 作为一个冻结集合保存到外部受控备份。另行安全保管相应配置、版本和凭据；暂存文件不是恢复依据。不能运行时依次复制两个数据库，不能混用不同时间的 identity/两库/快照。此流程尚无自动校验、签名清单和恢复导入工具，不声称已完成备份恢复演练。

完整的、停机后未再使用过的原目录可以在隔离旧进程后迁移给**同一身份、同一逻辑节点**继续运行，并校验相同格式和集群配置。历史备份不同：若该节点备份后继续投过票或确认过日志，回滚可能丢失任期/投票，不能直接以原 node_id 接回现役集群。有 quorum 时优先使用新 ID 的空 learner 从现役副本恢复。

永久失去 quorum 时，先隔离所有旧节点，保全全部副本和备份，由管理员确定可接受的数据损失边界；需要新 cluster.id、成员和凭据世代以及经校验的业务状态导入。当前没有 force-bootstrap、身份改写或旧快照新集群导入命令，不能用删除 identity.json 或修改 RocksDB 来代替。完整灾备工具、清单校验和演练仍是后续交付。

## 验证与尚未覆盖

`src/kernel/klog_daemon/tests/recovery.rs` 使用真实签名、本机多进程和可切断现有 TCP 连接的测试代理，覆盖：

- 全部 Raft 链路分区，管理入口仍存活；无 quorum 时写失败；恢复链路后无需进程重启、重新 bootstrap 或 membership 改写即可选主追平，并按原 request_id 收敛重试。
- learner 重启后旧 voter 意图不自动晋升；管理员显式晋升、默认计划不写入、陈旧版本拒绝、越权诊断拒绝。
- 三 voter 集群中替换损坏的离线 voter，保持三 voter 目标和 quorum=2，数据及去重结果保留，删除旧 learner 后旧进程重启不自动重新加入。
- 成员操作已提交但响应丢失，只发送一次写请求并回读结果；低磁盘诊断区分写入背压与 quorum。

成员变更中断与控制面压力组合见 [成员交叉验证](membership-pressure.md)，包含联合配置未应用时重启、切主后显式续接、快照携带联合配置和新旧 quorum 的独立判定。

既有测试继续覆盖 Fatal、普通全体重启、切主、存储错误、快照取消/发布失败、清理与 purge 后真实快照追赶。此文件的本机 TCP 代理测试覆盖连接开关；内核 netem、跨 VM 非对称分区、WAL EIO/只读启动拒绝和多位置 ENOSPC 已另有隔离场景，范围以 [故障演练](fault-drills.md) 的矩阵为准。凭据轮换、灾备导入和完整长跑仍待专项交付或执行，后续测试顺序见 [覆盖审查](test-coverage.md)。真实 Follower ENOSPC 已由有界独立 ext4 场景验证，包含多数派继续写和修复后原身份恢复，见 [故障演练](fault-drills.md)。另有三台专用 VM 的进程崩溃、Leader VM 重启和对称认证隧道分区，逐项核对全部确认日志与幂等结果，见 [故障演练](fault-drills.md)。这些 VM 运行独立 daemon，不是已集成的 BuckyOS 多 OOD；未修改原有 BuckyOS 节点。

恢复回归在验证已加入 learner 重启不自行晋升前，必须先观察该节点本地成员配置已应用且 `local_ready`；只看到 Leader 的成员列表不足以证明本地身份已建立。

对应实现：`src/kernel/klog/src/recovery.rs`、`src/kernel/klog/src/network/server.rs`、`src/kernel/klog/src/auth.rs`、`src/kernel/klog_daemon/src/admin.rs`、`src/kernel/klog_daemon/tests/recovery.rs`。
