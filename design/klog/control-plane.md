# klog 身份、初始化、成员与认证

本文描述当前独立 daemon 的行为。实例级 provider 接口已抽取，库调用方可以注入凭据、内存信任快照和 HTTP 传输，见 [接口契约](integration-contracts.md)。系统身份与安全通道尚未接通，daemon 的静态文件配置和显式管理方式不变；部署、成员编排及 Node Updater 仍按 [系统生命周期](system-lifecycle.md) 规划。

## 持久边界

在既有 RocksDB 和快照之前取得数据目录的进程锁，并读取 `identity.json`。这是复制基础设施的本地元数据，沿用持久状态设计中的直接文件存储例外，不依赖 system-config、RDB 或 NamedStore。

`identity.json` schema_version=1：cluster_id、node_id、bootstrap_node_id、device_did、stores_ready、initialized。cluster_name 仍是可变显示名；三个 ID 和设备 DID 不允许重配。文件通过临时文件、fsync、rename 提交，锁保持到服务退出。没有身份文件的非空目录、损坏/未知版本、身份不匹配以及已准备完成后缺失的 RocksDB 都拒绝启动，不自动认领或清空。首次创建中断可以重试创建尚未准备完成的库；已经初始化的节点不能退回全新集群。

该文件为未发布 klog 新增格式；原有无身份的实验目录不迁移。Node Updater 的审查说明登记这一边界，正式分发前补 reader。进程锁文件为可重建状态；首次身份文件发布前若仅留下临时文件，则拒绝认领目录，需要人工检查。其他临时文件为可丢弃状态，备份须保存身份、两份 RocksDB 与快照的一致集合。

## 唯一 bootstrap

每个节点必须配置相同的 cluster.id 和 cluster.bootstrap_node_id。只有该 ID 的节点可以设置 auto_bootstrap=true；其他空节点等待显式加入，超时和网络分区都不能触发自行初始化。已初始化节点只恢复，初始化错误向上返回，不当作“可能已经初始化”忽略。每个新建逻辑集群必须使用新的 cluster.id；同一个节点的数据不得复制给另一 node_id。这个约束依赖可信的一致配置，不提供跨机器克隆检测或失去 quorum 后的自动强制恢复。

## 成员变更

leader 串行处理成员变更，经过线性一致性屏障读取最新 membership。add-learner 对同 ID 和相同端点幂等，拒绝同 ID 换端点；remove-learner 拒绝删除 voter。晋升采用 leader 端的增量 promote-learner 操作，要求节点已是 learner 并追上已应用位置。完整 change-membership 需要 expected_membership 版本前置条件；拒绝陈旧版本、空 voter 集合、未知节点和未追上的新增 voter。

auto-join 默认只加入 learner；明确指定 voter 才请求晋升。重启已有 Raft 状态的节点不自动重新加入，防止已移除节点在重启后复活。尚未应用的 membership 期间拒绝新变更。已应用的 joint consensus 只允许 admin 用当前 expected_membership 和已记录的最后一组 voters 续接为单一配置；其他成员操作和临时换目标仍拒绝。中断原请求不会自动补齐第二步，管理员须先回读并审查 `resume-membership` 计划，见 [恢复运维](recovery.md)。若 auto-join 在加入 learner 后、晋升前退出，重启保持 learner，需管理者显式晋升；不会为了恢复启动意图自动改变已持久化 membership。

## 认证实现边界

复用 workspace 的 name-lib、jsonwebtoken、sha2。信任配置声明主体 DID、节点 ID 和授予的角色，私钥从节点本地 security 文件读取；权限不由请求自报。主体使用含 Ed25519 公钥的 did:dev；本地 PEM 私钥必须与 local_did 匹配，节点 ID 与 DID 在信任表中一一对应。请求签名绑定集群、接收节点、方法、URI、请求体摘要、有效期和唯一请求 ID。Raft、转发、管理和业务 RPC 均在执行前校验；节点加入/晋升只允许操作自身，整组成员管理需要 admin，业务读写分权。loopback 限制保留为网络约束，不代替认证。只读 cluster-state 允许已认证调用方发现接收节点 ID。JWT 使用 EdDSA，aud 同时包含 cluster.id 和 bootstrap_node_id，最长有效期 30 秒，允许 5 秒时钟偏差。所有 listener 共享进程内重放索引，Raft、转发、管理和业务入口分别设置总容量与单主体额度；满时返回可重试的 429，拒绝新凭据；缓存不跨重启保留，因此不能声称重启窗口内的全局防重放。应保持设备时钟同步。内部业务转发还要求主体属于本地已知 membership。Raft 的接收主体依据静态信任表，不能用落后副本的旧 membership 拦截新 leader 的快照/日志；Raft 协议继续判断 term 和成员状态。Raft 请求中的发起节点必须与签名节点一致，转发来源头不能冒用其他节点。

认证不替代传输保护；当前 Raft/inter-node 客户端使用 HTTP，签名只验证请求，响应没有独立签名。跨机器链路必须由安全隧道或受控本地代理提供双向身份校验与机密性；仅在远端放 TLS 终结点不能直接兼容当前 HTTP peer 地址。禁止在不可信明文链路上部署。正式接入时信任配置和凭据由系统身份及配置链路供应，不能把这里的静态配置当作已接入的动态 RBAC 或吊销服务。

## 验证目标

覆盖目录换身份、重复进程、身份/存储缺失、正常重启、双 bootstrap 拒绝、并发加入和晋升、陈旧成员版本、voter 删除误用、未知/未追上 learner、未认证/错误主体/跨集群/越权/过期/篡改/重放请求，以及带认证的多节点复制、切主、转发和重启。


## 配置与调用

daemon 的 `[security]` 是必填配置，包含 `local_did`、`private_key_file` 与 `[[security.principals]]`；每个主体声明 `did`、`roles`，节点主体额外声明 `node_id`。角色为 `node`、`admin`、`read`、`write`；admin 不隐含业务读写。私钥相对路径以主配置文件所在目录为基准。环境变量模式使用 `KLOG_SECURITY_FILE` 指向独立 TOML（无 `[security]` 包装），其中私钥相对路径以该文件所在目录为基准；bootstrap 使用 `KLOG_BOOTSTRAP_NODE_ID`。

同一集群的节点、admin 和业务调用者共享一致的可信主体配置，但各节点只保存自己的私钥。配置变更需重启生效；设备 DID 更换、密钥轮换、动态吊销和完整 Zone RBAC 尚需系统集成方案，不能改身份文件绕过。

Rust 业务客户端使用 `KLogSigner::from_pem(did, pem, cluster_id, bootstrap_node_id)`，再通过 `KLogClient::with_signer(signer, recipient_node_id)` 配置；request_node_id 是业务请求 ID 的命名字段，不能用作认证身份。管理客户端使用 `auth::send_request(builder, Some(&signer), Some(node_id))`。GET cluster-state 发现节点时可传 `None`，其他请求必须指定接收 node_id。客户端禁用重定向，代理不得改写已签名的 method、path/query 或 body。

`cluster-state.membership_version` 是当前 membership 的 Raft log index；`change-membership` 的 expected_membership 缺失返回 428，不匹配返回 409；应重新获取状态、评估目标再重试，不能盲目覆盖。`promote-learner?node_id=N` 是增量操作，原有 voter 保留。节点主体只能 add/promote 自己；删除和完整替换需 admin。add-learner 仅接受信任表已登记的节点 ID。端点更换使用新 ID 的 learner 追平后替换，不能在原 ID 上覆盖。管理 CLI 的计划、版本检查、替换和中断续接见 [恢复运维](recovery.md)。remove-learner / promote-learner 增加可选 expected_membership，CLI 必须携带，旧 API 调用保持可读。

默认 bootstrap 配置只约束可信部署中的唯一初始化者，不提供全盘丢失后的集群世代判断。集成 system-config/etcd 时须由其分配不可复用的 cluster.id、bootstrap 节点与身份；klog 自身不承担 system-config 冷启动。

节点连接拒绝返回 OpenRaft Unreachable，触发默认 500 ms 退避，避免断连时的立即重试循环。

运行健康、Raft Fatal 退出、readiness 与认证缓存配额见 [运行健康与控制面隔离](runtime-health.md)。

恢复的自动化边界、管理员操作、旧备份回滚风险和 TCP 分区回归见 [恢复运维与故障验证](recovery.md)。
