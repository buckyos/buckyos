# klog 50 万档与手动长跑入口

## 提交与范围

上一批连续离线恢复和快照安装中断改动已提交为 `d96800f390a9867424e1032963eef7bdccff8b54`（`Validate repeated offline recovery and interrupted snapshot installs`），分支为 `feature/klog`，未 push、未提 PR。本轮测试入口、夹具及文档改动保留未提交。

用户选择自行执行长任务。因此本轮只完成实际环境准入、参数化入口、短时实机验收和停止路径验证；完整 50 万条及小时/天级持续负载均未执行。可直接运行的命令、预算、结果交接及故障域方案见 [执行手册](../design/klog/scale-soak.md)，脱敏机器可读数据见 [baseline JSON](klog-scale-soak-baseline-2026-12-29.json)。

没有修改 klog 生产源码、协议、落盘格式、共享类型、依赖或生产默认配置。`doc/zh_CN/architecture-layers.md`、`kernel-storage.md`、`reuse-for-services.md` 关于 klog 尚未接入系统的描述仍成立；本轮为内部测试 CLI，不影响 SDK、前后端、构建模块、rootfs、scheduler 或已分发的 cmd_skills。没有调整 PVE 配置、扩内存、重启/硬停 VM 或操作宿主共享存储。

## 实际准入

PVE `192.168.1.56` 只有物理节点 `luren-pve`；读取时宿主可用内存约 39.94 GiB，local-lvm 可用约 2.12 TiB。三个专用 VM 为 2 vCPU、2 GiB RAM、16 GiB 系统盘和 32 GiB 独立 ext4 数据盘，UUID 与实验室清单一致。

| VM | 准入 MemAvailable MiB | 准入可用盘 GiB | 本轮收尾可用盘 GiB |
| --- | ---: | ---: | ---: |
| 104 | 1520.5 | 25.80 | 25.59 |
| 105 | 1565.1 | 26.98 | 26.85 |
| 106 | 1577.7 | 26.66 | 26.45 |

50 万档及长跑要求至少 1280 MiB MemAvailable、16 GiB 数据卷余量；其中 live/WAL 4 GiB、共享临时预算 8 GiB、客体现场 2 GiB、安全余量 2 GiB。单份快照上限 2 GiB。运行时 RSS >1536 MiB、MemAvailable <256 MiB、卷余量 <1 GiB 则停止。当前 2 GiB VM 仅通过受控首次试跑准入，不能据短跑宣布完整 50 万规模内存足够。若触发阈值，保留证据后另行扩为 4 GiB，不降低阈值。

`src/target/klog-validation/scale-500k-preflight/` 中结果为 `preflight_passed`，`validation_executed=false`；没有把准入当作负载通过。每轮执行会重新检查余量、时钟、身份、已有 owner 及包更新状态。

## 入口与判定

- `vm-large-state-500k`：50 万条 1 KiB 种子，Follower 离线后强制快照追赶，复用全日志字段、meta/CAS 历史、身份、分页及资源判定。
- `vm-soak`：种子量 2 万/10 万/50 万，持续阶段时长 60–86400 秒，发起速率上限 1–50/s；种子、追赶追加和持续写入合计不得越过 100 万条。
- 每约 30 秒记录固定桶延迟、确认写入、错误、CAS/过期版本拒绝、即时去重、三台资源/capacity/readiness。准备和末尾全量核验不算指定持续时长，检查窗口开销计入持续阶段，实际吞吐单独统计。
- 恢复去重锚点在全量扫描前校验，记录原请求年龄；达到 270 秒则明确报该项前置条件过期并阻止整轮通过，留出请求和时钟余量，不重试过期请求或延长产品 TTL。
- 运行中只更新最近窗口与计数，完整窗口顺序写 JSONL；结束再写紧凑 JSON。交接白名单包含大状态、长跑及三个节点资源汇总，不包含配置和私钥。
- `--pause-updates` 保存并暂停两项 APT timer，finally 按原状态恢复；已经运行的包更新服务会阻止启动。SIGINT/SIGTERM 先让内层 runner 回收自身子进程，再执行三台归属清理；超时后仍有强制终止兜底。

## 实机短验收与停止检查

两轮均使用 2 万种子、60 秒、5/s 发起上限，单份/临时预算为长跑档的 2/8 GiB。第一轮通过后完善去重时序、退出回收和报告写入，再进行第二轮；不是两轮完全相同源码的统计复测。

| 指标 | 首轮 | 最终 Rust 夹具轮 |
| --- | ---: | ---: |
| 最终全日志核对 | 21185 | 21123 |
| 持续阶段确认日志 | 297 | 295 |
| 持续阶段实际秒数 | 61.399 | 60.882 |
| Follower 恢复链路后追平秒数 | 8.275 | 10.401 |
| meta 键 / revision | 976 / 1314 | 976 / 1314 |
| 明确 CAS 冲突 | 290 | 290 |

最终 Rust 夹具轮：三个 PID 的 VmHWM 最大值为 159.79 MiB，100 ms 采样临时逻辑空间最大值为 85.88 MiB，恢复期间并行业务 P99 为 34.815 ms、恢复前对照 P99 为 17.396 ms。归档去重锚点年龄为 141.90 秒，最终 scratch/staging/非活动代均归零。这些只是小规模环境观测，不是 50 万结论或生产 SLO。

随后在离线造数达到 2000 条后向外层 runner 发送 SIGTERM。外层及内层均记录 failed，退出码 1，保留中断现场；8 个所属控制端进程回读为 0，三台 owner 均释放、APT timer 恢复。该轮是预期中断路径验收，不计入成功负载轮次。

收尾 SSH 回查 daemon/peer 均 inactive/disabled，无 owner、资源/故障 worker、所属 loop/dm。三个 boot ID 未变，daemon 二进制 SHA-256 仍为 `5852fddf3af011c5eba894b9e5814040181be135073899bf6c973ab9a5377901`；客体及控制端原始现场保留。

## 统计修正和验证边界

最终 Rust 实机轮运行中，报告收集白名单追加了三份节点资源汇总，另有单测覆盖并用最终收集器回收两轮既有结果；原始 runner 结果和源码指纹未重写。中断轮包含该收集器版本。

汇总时发现 `verification -> soak -> verification` 会把离开该阶段的约 61 秒计入旧版每阶段 `max_gap_ms`，但 JSONL 中采样一直连续。采样器现按相邻实际采样计算间隔，已补返回同阶段的监视循环回归。两轮历史汇总保留原数值，baseline 同时从原始 JSONL 重算 `raw_max_sample_gap_ms`，不把旧的阶段跨度冒充真实缺样。此最后的统计修正未再启动整轮 VM 测试；原始采样和资源峰值没有改写。

- Python 工具回归最终 68 项通过，包括参数边界、预算、只读准入、中断恢复、进程回收、私有材料排除及阶段间隔统计。
- Rust `cross_vm large_state`：11 项通过，6 项 VM 场景 ignored；ignored 不算已执行。
- 统一入口 `unit-runner`、`unit-vm-large-state`、`unit-vm-soak`：10 个选中项通过。后续报告收集和采样统计补测另跑上述 68 项 Python 测试。
- Cargo fmt、Clippy、git diff --check 通过；Clippy 保留既有 klog/公共测试辅助代码警告，本轮新增代码未新增告警。
- 完整 workspace 测试、完整 BuckyOS 构建、多 OOD 系统 DV、小时级长跑、完整 50 万条和真实独立物理故障域均未执行。

三个 VM 共享一个宿主，当前只能安排节点/链路/隔离存储层的模拟。下一阶段单 VM 硬停、两 VM 同时不可用与私有镜像间歇 EIO 的方案已列入手册，本轮没有执行。任意单宿主失效验收仍需要三个不同物理宿主、独立存储，并把控制端放在被测故障域之外。
