# klog

klog 是 BuckyOS 尚未接入系统的 Raft 日志与 meta 复制库，服务入口见 `../klog_daemon/`。当前不在系统安装清单中，system-config 不依赖它。

## 应用与恢复约束

- 每条已提交的 Raft entry 通过 `KLogStateStoreManager::apply_entry` 应用。业务数据、去重结果、ID 游标、last_applied 和 membership 在同一个存储事务内提交。
- 存储错误返回 OpenRaft `StorageError`，停止当前批次。CAS 冲突是可提交的业务结果。
- append 的五分钟去重窗口基于 Raft entry 中的 `accepted_at_ms`，由 leader 生成；状态机使用其单调最大值。副本应用、快速重放和重启不读取本地墙钟来判断去重，用户的 `timestamp` 不参与判断。request_id 命中不续期，过期后同键可以产生新日志。
- 快照在应用锁内取得业务数据、去重、游标和元信息。安装先暂存文件，校验后原子替换状态，成功才发布文件；状态已提交而文件尚未发布时，当前快照从持久状态重建。
- RocksDB 默认同步写。`state_store_sync_write=false` 保留为性能实验选项，不提供掉电后的持久性保证。内存后端用于测试，不跨进程保留数据。

## 格式边界

内部 Raft 网络、持久 envelope、state store 和快照均使用格式 2。klog 未随正式系统发布，本分支不转换旧实验格式。无版本的非空库、旧版或未知版本会报错，服务不会清空旧目录；测试请使用新目录，所有节点使用同一格式版本。

格式与原子性设计见 [持久状态设计](../../../design/klog/durable-state.md)。本分支已增加持久身份、唯一 bootstrap 配置、成员变更前置条件与四类入口的签名认证，见 [控制面设计](../../../design/klog/control-plane.md)。首次正式接入前还需完成 Node Updater reader、系统凭据和信任配置供应、传输保护、去重及日志容量治理。

## 验证

在仓库 `src/` 下运行：

```bash
cargo test -p klog -p klog_daemon -- --test-threads=1
cargo test -p klog state_machine_safety -- --test-threads=1
cargo clippy -p klog -p klog_daemon --all-targets
```

现有 GCC 15 环境编译 RocksDB 8.10 时需要补充 `CXXFLAGS='-include cstdint'`；这是构建环境参数，不改变依赖版本。

快照期间 apply 会等待，恢复时可能重新生成完整快照；尚未进行大数据量的停顿和吞吐验收。


## 客户端认证

真实 daemon 必须配置 `[security]`，没有匿名运行模式。业务调用者用已授权的设备 DID 和对应 PEM 创建 `auth::KLogSigner`，并调用 `rpc::KLogClient::with_signer(signer, recipient_node_id)`；同一业务请求的重试每次重新签名。读和写分别需要 read、write 角色，管理使用 admin，Raft 与内部转发使用 node。配置格式与接入边界见控制面设计。

JWT 绑定请求、集群与接收者，30 秒有效、5 秒时钟容差；防重放缓存仅在当前进程有效。HTTP 响应未签名，peer URL 当前为 HTTP，跨机器部署需要系统安全隧道或本地受控代理提供传输保护，不能只靠请求签名。

## 运行健康与认证容量

admin 提供签名保护的 `/klog/admin/health` 和 `/klog/admin/ready`，仅 node/admin 可访问。readiness 包含限时多数派确认；失去多数派时保留进程等待恢复，Raft Fatal 则触发 daemon 非零退出。Raft、转发、管理和业务认证缓存额度独立，容量耗尽返回 429 `OVERLOADED`。配置、状态字段和验证边界见 [运行健康设计](../../../design/klog/runtime-health.md)。
