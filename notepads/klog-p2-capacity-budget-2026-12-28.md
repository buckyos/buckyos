# klog 容量追赶预算与诊断实施记录

## 基线与范围

上一批确定性 GC、retention 和低磁盘背压已按用户要求提交为 `e508e70f7`。本轮在 feature/klog 上继续改善长期运行的清理调度、故障等待和容量诊断；不推送、不提 PR、不接入线上节点。

## 实现

- 每轮最多 8 批、250 ms 发起预算，每轮后休息 1000 ms，均可配置；复制应用的每批 128 上限不变。
- 提交超过两秒继续等待同一个 Raft future，避免未决维护请求堆叠；磁盘采样独立轮询，不因等待此请求而停止。
- admin 本地容量接口及 health 运行指标展示清理水位、截断过期采样、磁盘余量、执行批数/耗时、失败和未决时长。
- 状态采样最多读取 129 个过期索引项，不扫描全库、不推进复制时钟、不触发写入。

实现入口：`src/kernel/klog_daemon/src/maintenance.rs`、`src/kernel/klog_daemon/src/config.rs`、`src/kernel/klog/src/capacity.rs`、`src/kernel/klog/src/state_store/store.rs`、`src/kernel/klog/src/network/server.rs`。

## 验证

完整 `cargo test -p klog -p klog_daemon --offline -- --test-threads=1` 通过 156 项（库 90、daemon 单测 29、集成 37），0 失败、0 忽略；最后新增多数派丢失和角色断言后，`cargo test -p klog_daemon --test capacity --offline -- --test-threads=1` 再次通过 3 项。fmt、all-target clippy、git diff --check 和 25 处文档相对链接校验通过，clippy 相比前批没有新增告警。

定向检查通过 10 项，覆盖 4113 项积压、内存快照/RocksDB 重启、慢应用预算、未决请求与六秒磁盘轮询、配置边界和真实 daemon 多批清理。1537 条单节点短跑首次观测写入约 1.77 秒，retention 约 2.16 秒、13 批；该数值只描述本机烟测，不作为生产吞吐承诺。

测试日志：`/tmp/klog-capacity-followup-full.log`、`/tmp/klog-capacity-followup-final.log`、`/tmp/klog-capacity-followup-clippy.log`。构建复用已有 GCC 15/RocksDB 工作区设置 `CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6`；未修改依赖源码。

## 联动与剩余边界

无新依赖，持久格式、快照和 Raft 命令保持 4，不需要新增 reader。新增接口限于未发布的 admin JSON 及 health 字段；已更新模块 README、设计和 TODO。检索 `doc/zh_CN/`、`sdk/zh_CN/`、内置 cmd_skills，现有正式文档只声明 klog 未接入/未随系统安装，本轮不改变这些声明；没有共享 buckyos-api/SDK/前端或已发布 CLI 消费方。

未执行全 workspace 测试、完整系统构建、已激活 Zone DV、真实多主机/磁盘耗尽及容量长跑。首个消费者安全水位汇总、系统采集器/外部告警、物理空间归还、快照临时盘峰值与阻塞 IO 治理仍待推进。本地采样不保证全局一致，时间预算不能中断同步 IO 或已提交的 Raft 操作。
