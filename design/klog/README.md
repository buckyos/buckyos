# klog 设计与验证

klog 是独立的 Raft 日志组件，尚未随 BuckyOS 安装。当前实现与待接入的系统能力分开描述；文档中的规划不代表已有可调用 API、格式转换器或系统运维能力。

## 系统接入设计

2026-12-31 的接入设计以 `feature/klog` 的 `afb7e6af5` 为原始源码核对点，设计提交为 `4959f8762`。后续阶段 A 已抽取实例级 provider 并保留静态身份/HTTP 实现；系统适配尚未完成，不注册服务、不改变协议和持久格式，不引入依赖。

1. [接口契约](integration-contracts.md)：身份、信任与传输的实例级注入，错误与取消语义，以及本机验收清单。
2. [系统生命周期](system-lifecycle.md)：唯一初始化、期望状态与成员事实、启停和替换、Node Updater、备份恢复及分阶段交付。
3. [持久状态](durable-state.md)：当前数据分类、格式、原子性和正式发布前的升级约束。

## 当前行为

| 文档 | 范围 |
| --- | --- |
| [控制面](control-plane.md) | 持久身份、bootstrap、成员变更和静态认证 |
| [业务契约](api-contracts.md) | CAS、幂等、分页、保留范围 |
| [运行健康](runtime-health.md) | Fatal、readiness、认证缓存隔离 |
| [容量治理](capacity.md)、[查询预算](query-resources.md) | retention、GC、磁盘背压、查询资源上限 |
| [快照与 IO](snapshot-io.md)、[流式快照](snapshot-streaming.md) | 构建隔离、快照复用、generation 切换及空间预算 |
| [恢复运维](recovery.md) | 现有管理命令、joint 续接、自动恢复边界 |

## 验证入口

从 [统一验证](validation.md) 和 [覆盖审查](test-coverage.md) 开始；具体工作负载见 [参考模型与业务历史](model-history.md)、[retention 恢复交叉](retention-recovery.md)、[成员与控制面压力](membership-pressure.md)、[多 seed 回归](seed-regression.md)。

隔离环境见 [故障演练](fault-drills.md)、[跨 VM 大状态](vm-large-state.md) 和 [50 万条准入与长跑](scale-soak.md)。阶段 A 已有本机 provider 回归并映射到 `unit-library`；完整系统接入验收仍按前两份设计逐项交付，不把设计清单本身计作已执行用例。
