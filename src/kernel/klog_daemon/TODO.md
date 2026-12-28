# klog_daemon TODO

本清单以 feature/klog 的 P1 提交 `719fc8a44` 为基线。详细依据、顺序和验收条件见 [P2 复核记录](../../../notepads/klog-p2-review-2026-12-28.md)。当前实现及安全边界见 [控制面设计](../../../design/klog/control-plane.md)。P2 第一组的实现与验证见 [运行健康实施记录](../../../notepads/klog-p2-runtime-health-2026-12-28.md)。

## 已完成

- [x] P0：原子应用、存储错误传播、完整快照与复制逻辑时钟去重。
- [x] 持久集群/节点/设备身份、目录锁和指定唯一 bootstrap。
- [x] learner 默认加入、增量晋升、复制进度检查和整组成员版本前置条件。
- [x] 四类入口的签名认证及 node/admin/read/write 角色；管理入口保留 loopback 限制。
- [x] 错误集群 seed 拒绝、重复 bootstrap 拒绝及带认证的集群回归。
- [x] strong_read 在 leader 经线性一致性屏障读取，follower/learner 转发；普通查询默认最终一致。
- [x] 不可达 peer 使用 OpenRaft 退避。

- [x] Raft Fatal 联动限时退出，health/readiness 区分引擎存活、本地状态与多数派可用。
- [x] Raft/forward/admin/client 认证重放容量与主体配额隔离，保留跨入口防重放。
- [x] 存储故障触发 Fatal、排空、跨入口重放、三节点多数派恢复与缓存耗尽回归。
- [x] 日志/应用/快照/purge 位置、复制进度、最近多数派确认间隔与缓存占用统计。

- [x] 持久全局 meta 版本与 put/delete CAS、认证 DID 幂等作用域与内容冲突、带版本游标分页；见 [API 契约](../../../design/klog/api-contracts.md)。

- [x] 确定性有界去重 GC、管理员确认的 retention 水位、索引原子清理、低磁盘写入背压与恢复；见 [容量治理](../../../design/klog/capacity.md)。

- [x] 多批维护的时间/批数预算、独立磁盘轮询、单个未决维护请求、本地容量诊断与积压回归。

## 下一阶段，按建议顺序

- [ ] 首个消费者的确认水位汇总、实际写入/清理吞吐与容量长跑验收。
- [ ] 系统磁盘容量告警、快照耗时指标与系统监控采集器。
- [ ] 阻塞 IO 隔离，查询扫描/响应字节预算和有界任务队列。
- [ ] 大状态快照的锁时长、内存、临时盘与恢复优化，保留 P0 原子性。
- [ ] 成员维护、节点替换、端点迁移、一致备份/恢复工具和操作流程。
- [ ] 随各项实现补网络分区、存储故障、快照中断、长离线追赶与长跑验收。

## 正式启用前必须完成

- [ ] 验证并接入双向安全传输，不能把 HTTP 请求签名当作响应认证或加密。
- [ ] 接入 BuckyOS 身份/权限与配置供应，支持可信更新、撤销和明确的轮换流程。
- [ ] 在 system-config/etcd 之后接入构建、安装、node-daemon/scheduler 与监控；不承担 system-config 冷启动。
- [ ] 注册正式持久格式 reader，完成升级、灾备与真实多 OOD 验证。

## 后续按测量结果决定

- [ ] follower ReadIndex/本地强一致读优化；当前 leader 转发方案保留，先证明读流量确实构成瓶颈。
- [ ] 批量写入、group commit、进一步索引和压缩优化；不能牺牲默认同步持久性和确定性应用。
