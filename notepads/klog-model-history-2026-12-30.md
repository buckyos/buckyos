# klog 独立模型与业务历史验证记录

## 分支与范围

工作目录 `/home/bucky/work/buckyos-klog`，分支 `feature/klog`。上一轮覆盖审查和盘点已提交为 `8f918ac2ea3b50dc917e389af078cbc6b8e1f023`（Document coverage gaps and cross-validation priorities）。本轮实现留在工作区，未提交、未推送、未创建 PR。

仅本机隔离数据库、凭据、回环端口和三 daemon 进程；没有连接或操作 PVE/三台测试 VM。没有运行跨 VM 验收或长跑。Cargo 使用 offline、CARGO_BUILD_JOBS=2、已有 GCC 15 CXXFLAGS；验证入口只显式选择本机场景。

## 实现

- 保留原 OpenRaft 三个存储套件，新增 RocksDB 日志＋RocksDB 状态组合。
- 独立模型，三个 seed 各 330 个操作，四种后端/快照配置，共 3960 次 apply 对照；每步还比较查询、meta 分页、维护计数和位置。每条序列/后端插入七次快照往返，磁盘后端插入五次重开。
- 有界历史检查器及正反例；客户端超时操作可以晚于超时才提交，全局 revision 跨 key 验证，搜索耗尽/不支持的请求为 Inconclusive，空历史拒绝。
- 六个本机业务用例：三种已提交回复丢失、CAS/ABA/强读并发、无 quorum 强读拒绝后恢复、手写 REST/JSON-RPC 与 Rust 客户端交叉读取/重试。保存五段业务历史（分别 7～13 次调用）和 wire fixture 响应。
- 请求 intent 在调用前同步，历史投影从实际 method/params 构造；保留结果、错误、单调时钟区间和故障上游证明。新增三个 catalog 场景，场景总数为 55。
- 模型发现并修复候选 generation 的后台 SST 清理与 fsync 竞态，增加候选库关闭后的真实子进程退出点；其余原子发布/purge 屏障不变。

## 失败与诊断

`src/target/klog-validation/local-model-history/` 保留全部轮次。

第一次直接模型运行在 retained_through=0 的判断上失败：模型误将零水位当成已清理范围，修正为没有清理时正常读取；`state-model.log` 保留此夹具失败。

第一轮统一验证 `validation/result.json`：143 passed、1 failed、0 not_run。失败为模型原生快照安装中的 ENOENT。增加上下文后，在 seed 0、Checkpoint、step 319 看到 `Sync generation file .../000087.sst: No such file or directory`；`state-model-debug.log` 和 `state-model-context.log` 保留诊断。操作序列可重放，触发步骤随原生后台调度变化，不承诺复现相同调度。

修复在候选库校验和 flush 后关闭 DB，待后台工作结束再同步稳定目录，之后重开并执行既有原子发布。没有忽略 ENOENT，没有降低 fsync 要求。四个进程中断点（quiesced/prepared/published/synced）检查恢复旧/新完整状态。修复后的直接完整模型对照通过（`state-model-fixed.log`）。

## 最终验证

`src/target/klog-validation/local-model-history/final-validation/result.json`：**151 passed、0 failed、0 not_run**。

| 场景 | 通过数 |
| --- | ---: |
| unit-library | 127 |
| cluster-api-contracts | 2 |
| cluster-capacity | 3 |
| cluster-recovery | 4 |
| cluster-snapshot-io | 2 |
| unit-state-model | 1 |
| unit-history-checker | 6 |
| cluster-business-history | 6 |

模型执行约 67.39 秒；单个业务集群用例约 2.10～4.17 秒。这是本机功能回归的时长，不是性能验收。

`replay-validation/result.json`：**7 passed、0 failed、0 not_run**。通过 KLOG_MODEL_REPLAY 重新读取已保存的 trace-0，跨四种后端重放；通过 KLOG_HISTORY_REPLAY 重新读取已保存的真实 13 调用 CAS/ABA 历史。该轮还执行所有历史正反例，包括必须在客户端超时后才提交的合法序列。回放不启动三节点集群。

Python 工具回归 **68 passed**，见 `python-tests.log`。`cargo clippy --offline -p klog -p klog_daemon --all-targets` 完成，见 `clippy-final.log`；本轮新增的代理类型复杂度警告已消除，保留原有 workspace manifest、既有代码警告。修改文件 rustfmt 检查、git diff --check 和内部文档链接检查通过。

初轮和后续重放之间有测试证据字段、模型边界、检查器正例及类型别名的完善，不能用某轮 source 摘要代表所有轮次。最终统一回归覆盖当前生产修复及六类业务用例；重放轮覆盖最后的历史检查器正例。保留每轮独立 source 摘要和原始失败，不用后续成功覆盖失败记录。

## 边界与后续

- 并发历史暂不支持 TTL 跨界、后台 retention/GC、分页、成员变化。TTL/GC/retention 目前在独立状态模型覆盖，不能据此宣称这些活动与网络故障的并发历史也已验证。
- 分区用例关闭全部 Raft 通信；保留多数派、只隔离旧 Leader 的定向拓扑仍待补充。
- 恢复多一次 DB 重开，50 万和跨 VM 的追平耗时/RSS/暂存峰值影响尚未测量。等待操作者的长跑结束及结果返回，再安排跨 VM 复测。
- 未运行完整 workspace cargo test、系统 buckyos-build、真实设备掉电或多 OOD 验收。
- 无新增依赖、协议字段或持久格式变化。公开 doc/zh_CN 仅将 klog 标记为未接入组件，现有描述仍准确；sdk 和 buckyos_admin 没有需要随本轮测试/内部恢复修复变更的接口或操作手册。内部模型/快照/验证设计及 TODO 已同步更新。

下一步优先 retention/GC＋Follower 快照追赶/重启的交叉场景，再扩有多数派的隔离旧 Leader、安装期间切主和成员变化。规模测试与长跑结果单独分析。
