# klog 系统接入接口契约

> **规划（部分实现）：** 本文定义系统接入的完整目标。阶段 A 已抽取实例级凭据、信任快照及传输接口，保留静态身份和 HTTP 实现，实际 API 与边界见第 3.3 节。系统身份供应、双向安全通道和部署编排仍待实现；HTTP/JSON-RPC、Raft 编码、配置和持久格式不变。原设计核对基线为 2026-12-31、`feature/klog@afb7e6af5`。生命周期和交付顺序见 [系统生命周期](system-lifecycle.md)。

## 1. 当前实现与接入目标

| 维度 | 当前实现 | 本设计的目标 |
| --- | --- | --- |
| 身份 | `from_config` 保留 PEM / `did:dev`；`from_providers` 可注入凭据及信任快照；daemon 静态文件配置仍需重启 | 系统供应稳定主体、签名能力和有版本的权威信任快照 |
| 传输 | Raft、转发、业务、管理、加入和健康探测通过实例级 `KLogRequestClient`；默认仍为 HTTP | 接入安全传输，认证目标与响应来源 |
| 系统配置 | daemon 读 TOML/环境变量，系统未安装 klog；system-config 当前默认 Sled | adapter 消费 system-config 配置，不依赖其底层存储；etcd 是目标方案 |
| 生命周期 | 本地身份锁、唯一 bootstrap、显式成员 API 已有 | 系统管理层装配和编排，不进入状态机 |

klog 保留 RocksDB 复制基础设施边界，不改为依赖其上层的 RDB、DCFS 或 NamedStore。既有文件存储例外见 [持久状态](durable-state.md)。

## 2. 依赖与装配

```mermaid
flowchart TB
    E["etcd（目标方案）"] --> S["system-config"]
    S -->|配置与期望状态| A["klog_daemon 的系统适配层"]
    I["系统身份供应"] --> A
    G["Gateway 安全通道"] --> A
    A -->|实例级注入| K["klog 核心"]
    C["DCFS / 上层服务"] -->|Client API| K
    N["scheduler / node_daemon"] -->|安装与启停| A
    K --> D["本机持久状态"]
    U["Node Updater"] -->|停服后的 reader| D
```

核心定义小接口，daemon 在构造服务前一次性注入实例。provider 对象的生命周期覆盖服务实例；更新通过对象内的不可变快照发布，不使用进程全局注册表，不让业务调用者在每次请求时重新注册服务端 provider。

先在 daemon 中实现系统适配模块；只有出现实际复用需求才拆库。核心不引用 BuckyOS 全局 runtime，也不自行启动 Gateway、访问 etcd、申请系统登录或执行安装迁移。上层客户端只持有所需凭据和传输实例，不能取得节点管理权限作为默认权限。

Gateway 的 `Tunnel` / `TunnelBuilder` 可作为适配基础，但原始 stream 不自动等于本文要求的已认证对端。选用已有库或本机 Gateway 代理时，都必须满足第 5 节。生产依赖引入在实施时单独按仓库规则确认，本轮不增加依赖。

保留静态身份和现有 HTTP 实现供独立本机/隔离实验使用；系统运行配置必须显式装配安全传输，缺失就拒绝启动。不能因为测试实现可用而在生产 profile 中自动回退。

## 3. 接口及数据契约

以下是逻辑签名，不是可复制编译的 trait。数据结构均为进程内契约；系统配置和缓存若需持久化，须由其所属模块单独声明 schema 和 reader，不能将这些结构直接序列化形成隐含格式。

| 接口 | 操作与输入 | 输出与约束 |
| --- | --- | --- |
| `CredentialProvider` | `acquire(local_principal, purpose, deadline)` | `CredentialLease`：稳定主体、key ID、凭据代次、有效期及不导出私钥的签名句柄；不允许回退成其他主体 |
| `CredentialLease` | `sign(request_binding, deadline)` | 同一 lease 的凭据及签名结果；绑定现有 audience、recipient、method、URI、body 摘要、有效期和请求 ID，不另造签名协议 |
| `TrustProvider` | `snapshot(cluster_id, access_plane)` | 本地、不可变、完整的 `TrustSnapshot`；无网络或文件等待；没有有效快照则显式失败 |
| `TrustSnapshot` | `resolve(principal)`、`authorize(principal, action)` | 经系统身份链验证的校验材料、节点映射和授权结果；未知主体拒绝，不在请求路径触发无限解析 |
| `PeerTransport` | `send(target, plane, signed_request, deadline, cancellation, budgets)` | 经过身份验证的响应流和 `PeerContext`；遵守字节、并发、超时及取消约束 |
| `PeerTransport` 接收侧 | 装配监听入口并向 handler 交付 `PeerContext` | 入站与出站使用同一身份策略；核心不从任意 HTTP 头推断通道身份 |

所有 provider 支持并发使用，不能持有 klog 的 mutation、installation 或成员变更锁执行外部 IO。捕获快照只保留有界内存引用；后台刷新不得向 Raft apply 注入本地时间、配置或权限判断。已提交命令仍按复制的数据确定性执行。

### 3.1 稳定标识

| 标识 | 权威与生命周期 |
| --- | --- |
| `cluster_id`、`bootstrap_node_id` | 部署方首次分配并持久保存，与本地 identity 校验；集群重建使用新 cluster ID |
| `node_id`、设备主体 DID | 一个逻辑 Raft 节点的绑定，不能通过更换证书或改显示名变更 |
| `key_id`、凭据代次 | 可轮换的认证材料；不参与业务幂等键，不代替 node ID |
| 业务主体 DID | 经授权确认的原始调用者；继续作为 `(DID, request_id)` 的作用域 |
| 网络拨号地址 | 找到指定对端的路由信息；本地临时隧道端口不写入持久 membership |

当前 identity 中的 `did:dev` 直接绑定密钥。它不能在不换 DID 的情况下轮换内嵌公钥，也不能在 provider 中静默映射成另一个持久 DID。首期系统接入使用系统稳定设备 DID；已有实验节点改身份须按新 ID 替换，或另行提供明确的离线迁移，不能直接改 `identity.json`。真正更换设备与同一设备轮换凭据是不同操作。

首期请求继续沿用 `kid=iss=主体 DID`、现有 EdDSA/JWT 及 30 秒有效期上限；`CredentialLease.key_id` 是内部材料标识，不直接改写 JWT 的 kid 语义。轮换期每主体至多保留两份系统批准且各自有效的校验材料，由既有验签库验证；不能无界遍历历史公钥。签名请求的有效期还必须受凭据有效期约束。不支持材料集合的阶段只能显式协调切换，不能宣称已经支持无中断轮换；将来若给 JWT kid 引入独立 key ID，应单独处理协议兼容。

### 3.2 信任快照

`TrustSnapshot` 至少包含权威标识、cluster ID、单调 revision、有效起止时间、主体校验材料、允许的节点 ID/DID 映射及角色、撤销信息、配置来源版本。只在同一权威和集群内比较 revision；权威变化需要显式部署流程。条目数和总字节必须有上限，发布前验证完整性，再一次性替换；不能让读者看到一半新键、一半旧权限。

角色沿用 `node/admin/read/write`，admin 不自动获得业务读写。系统 RBAC 由 adapter 映射，核心不理解系统角色名称；现有权限是集群级角色，不宣称已有按日志 source 或 meta 前缀的租户隔离。需要细粒度权限时另行设计 API 契约。

身份来源负责验证 DID 文档和控制关系。请求自带 DID 文档、角色或一个能解析到公钥的名字，都不足以获得权限。Raft 认证仍不能使用落后副本的旧 membership 拒绝已受信的新 Leader；Raft 协议自身检查 term/membership。业务转发保留当前受信任节点模型：发送节点签名绑定 `origin_did` 与原始内容，Leader 校验发送节点资格和 origin 的写权限；不把它描述为业务端到端委托证明。

### 3.3 阶段 A 的实际 Rust API

入口为 `src/kernel/klog/src/providers/`，没有新增依赖、持久字段或系统配置：

- `CredentialProvider::principal/acquire(deadline)` 返回 `Arc<dyn CredentialLease>`；lease 提供主体、可选有效期和异步 `sign_request`。通过 `KLogHttpError` 区分身份错误、供应不可用和 deadline，供应故障保留可重试分类，但客户端不自动重发。静态 `KLogSigner` 实现两者，保留 `from_pem`、原签名协议和直接签名测试方式。有限有效期的自定义 lease 必须把 token 有效期限制在材料有效期内；系统轮换材料的实现仍在阶段 B。
- `TrustSnapshot::from_static_principals` 复用现有 `did:dev` 校验材料，验证角色、唯一节点映射、bootstrap 与管理员。最多 10000 个主体，DID/cluster ID 最多 1024 字节；revision 和可选过期时间是进程内元数据，不写盘。
- `InMemoryTrustProvider::publish` 原子替换完整快照，拒绝不同集群/bootstrap、非递增 revision 和已过期更新。`TrustProvider::snapshot` 在同一发布代次内返回同一不可变 Arc；准入前发现发布代次变动就拒绝并要求新请求。旧请求持有的快照不变，重放索引也不随刷新清空。信任供应不可用或快照过期返回 503，签名/主体错误仍为 401，避免将依赖故障当作调用者身份无效。静态配置没有新增有效期配置，仍按原配置使用；没有权威链解析、跨重启防回退或自动后台刷新。
- `KLogRequestClient::with_credentials/with_transport/with_timeout` 装配实例；`send` 接收接收节点和访问面。一次 deadline 覆盖凭据获取、签名及发送，进入 HTTP 发送前将剩余预算写入 request timeout；实际正文读取继续受 reqwest timeout 约束。Future 取消停止该调用，不自动重发；自定义 provider 的后台 IO 生命周期由它自身保证。
- `PeerTransport::send` 当前接收 reqwest Request 与包含接收节点、访问面、deadline 的 `RequestContext`，返回 reqwest Response。`HttpTransport` 是已有 HTTP 行为的适配，不提供 `PeerContext` 或双向身份保证。构造默认客户端时禁重定向；调用方显式传入自建 reqwest client 时，也必须禁重定向。未来安全 adapter 需补齐第 5 节，而非把当前 HTTP 实现标为安全通道。
- `KLogAuth::from_providers` 校验本机主体与节点绑定并装配认证；`request_client()` 替代内部调用者取得具体 signer。网络工厂、转发/业务客户端和服务装配可使用 `with_request_client`；daemon 与 CLI 的现有配置保持不变，基准/测试用的 `auth::send_request` 保留原静态签名辅助路径和调用方 reqwest client 的超时设置，不覆盖为 provider 默认值。

阶段 A 尚没有生产系统 profile、可信本地代理入口、传输端验证的远端 DID、轮换 key set 或新的控制面状态 API，不能据此宣称系统安全接入完成。

## 4. 更新、过期与权限边界

1. 每次请求获取一致的信任快照，校验签名、集群/接收者、权限及重放。异步签名或等待额度结束后，在交付业务操作前确认凭据与授权仍有效；已撤销或已过期则拒绝。
2. 新请求的授权边界是最终准入检查。之后已交给 Raft 的操作可能继续提交；撤销不回滚已接受的操作。取消和超时也不表示没有提交。
3. 凭据轮换先发布新校验材料，再切换签名者，最后撤销旧材料。允许的重叠期必须受明确有效期限制；撤销旧材料后，不得用旧连接或缓存继续接受新请求。
4. 长快照流在有界分块/时间间隔检查通道授权和取消。安装提交前发现撤销则丢弃候选；跨过提交点后按原子安装规则完成，不能回滚已发布的状态指针。记录实际提交结果，不把“调用方已取消”当作未安装。
5. 重放索引仍归 klog 管理，并保留 Raft、转发、管理和业务的隔离额度。换 provider、刷新信任或轮换密钥不能清空索引形成重放窗口；进程重启后仍不承诺全局防重放。

| 情况 | 已有节点的数据与复制 | 新 bootstrap / 加入 / 成员管理 |
| --- | --- | --- |
| 配置源暂不可达，当前凭据与信任快照有效 | 按有效快照继续，实际读写仍受 quorum、磁盘和健康约束 | 系统控制器暂停产生新计划；不能用旧部署意图推进 |
| 缺凭据、信任过期、主体撤销或时钟无法满足有效期校验 | 拒绝依赖该身份的新请求，不降级为匿名或明文；保留原数据 | 等待有效材料或报告部署错误 |
| 原节点重启，只有有效的系统本地可信材料 | 可按同一身份恢复，仍不自动重新加入或 bootstrap | 不从本地旧配置猜测新成员意图 |
| 重启后不能取得有效信任材料 | 等待依赖，不能自行延长旧快照有效期 | 不初始化 |

首期 adapter 不另建私有离线信任数据库。系统供应方若提供可离线使用的材料，必须负责其来源验证、有效期、撤销版本和防回退；缺少这些能力时就等待在线供应。进程内拒绝低 revision 不能被表述为跨重启防回退。刷新间隔、有效期上限和授权撤销收敛时间必须显式配置并纳入生产验收，没有无限期宽限模式。

## 5. 安全传输与资源契约

`target` 包含逻辑 cluster/node ID、预期设备主体与路由信息；`PeerContext` 包含实际对端主体、认证材料代次、通道有效期和安全属性。Raft/转发的通道身份与发送节点签名绑定；业务入口允许“连接设备”与“业务主体”不同，但必须分别验证，不能把设备身份自动升级成用户权限。节点转发后仍按第 3.2 节验证 origin。

接收端集群/节点绑定继续由请求认证验证；发送端通过预期设备身份和配置的服务端点验证响应来源。Gateway 代理需防止本机其他进程冒充目标 listener。若采用本地代理，必须提供受权限保护的 socket/IPC 或等价隔离；仅监听 loopback、附加 `X-Peer-DID` 头不足以建立这个信任边界。首期可保留请求签名，在安全通道上使用现有 HTTP 载荷。

Raft 目标必须精确定位，不能使用任选实例的服务负载均衡。首次接入不改 `KNode` 的持久编码：已有端点变化仍走新 ID 替换；adapter 可解析已有逻辑目标到本次拨号路径，但不能借此覆盖持久节点身份。原 ID 的可变端点发现是后续独立协议工作。

所有 Raft、inter-node 转发、业务/管理客户端、Leader 探测及 readiness 转发都要纳入适配，不能只替换一类 RPC。禁止自动跟随重定向或回退到不安全协议；代理不改写签名的 method、path/query 和正文。

| 资源 | 必须满足的契约 |
| --- | --- |
| 控制请求 | 心跳/投票与管理保留有界额度，不因快照或业务排队无限等待 |
| 快照 | 归档逐块收发；并发、单次和总空间受既有预算约束，不复制整份归档到内存；现有每个 RPC 的有界正文仍按原方式签名，不宣称已支持任意 HTTP 流式正文签名 |
| 请求/响应 | 执行端与客户端均保留已有 body/响应字节限制，声明长度与实际长度都校验 |
| 连接池 | 按目标身份、安全策略和凭据代次隔离；有界连接数与空闲回收，撤销后不复用旧授权 |
| 超时 | 一次端到端 deadline 覆盖排队、解析、连接、签名和传输，内部重试不能重置预算 |
| 取消 | 停止新增工作并关闭流；后台 IO、文件引用和空间预留等实际任务结束后释放 |

## 6. 错误与调用结果

以下是 adapter 内部错误分类，不新增 HTTP 状态或 wire enum。实现时保持 [既有业务错误契约](api-contracts.md)，保留错误来源、阶段和可重试性。

| 分类 | 调用方行为 |
| --- | --- |
| 身份/权限不匹配、凭据撤销、目标身份错误 | 拒绝，不尝试其他身份或不安全通道；更新材料或部署配置后再发起 |
| 无有效信任、依赖不可用、队列满 | 在原 deadline 内有限退避；不得转成“空配置”或继续初始化 |
| 连接尚未发送即失败 | 按既有 OpenRaft 网络退避/业务重试约定处理 |
| 发送后断开、超时、调用方取消 | 结果可能未知；provider 不自行重放有副作用的业务或成员操作 |
| 存储错误/损坏 | 保留存储错误和 Fatal 语义，不能包装为可无限重试的网络故障 |

Raft 重传由 OpenRaft 管理。业务 append 使用同主体、同 request ID、同内容在有效去重窗口内重试，每次重新签名；CAS 冲突重新读取；成员操作回读实际 membership 后重新规划。provider 不生成第二套业务幂等机制。

日志至少可关联 cluster/node、请求 ID、访问面、目标、信任 revision、凭据代次、失败阶段和耗时；不记录私钥或完整 token。上述维度用于诊断日志，不全部作为高基数指标标签。健康报告需要暴露身份/信任/通道就绪原因，这是待实现扩展，现有 `live/ready` 不能冒充 provider 就绪检查。

## 7. 接口验收清单（分阶段实现）

| ID | 场景与通过条件 | 层次 |
| --- | --- | --- |
| KC-01 | 同进程两个实例、不同集群和 provider；刷新一方不能改变另一方权限、连接或缓存 | 本机单测 |
| KC-02 | 命名设备 DID 与业务主体；凭据轮换前后同业务请求仍去重，旧材料撤销后新请求拒绝 | 本机集成 |
| KC-03 | 原子信任发布、陈旧 revision、未知主体、过期、刷新失败；无半更新、无匿名降级 | 本机单测/集成 |
| KC-04 | 错误对端、跨集群、伪造本地代理头和不安全回退均拒绝；真实双向通道成功 | Gateway 本机集成 |
| KC-05 | 快照和业务饱和时控制请求有界响应；认证额度不串用；连接/内存/预留恢复基线 | 本机压力 |
| KC-06 | 慢签名、连接中断、响应丢失和取消；不重复成员写入，业务历史满足原 CAS/幂等契约 | 本机故障 |
| KC-07 | 快照中撤销身份或关机；提交前不换指针，提交后不回滚，后台引用和预留最终释放 | 本机存储/传输交叉 |
| KC-08 | 配置/身份服务中断及重启；按有效期矩阵运行，无重复 bootstrap，无 provider IO 占用 mutation | 本机集成 |

阶段 A 的 `auth::provider_tests::*` 已映射到统一 runner 的 `unit-library`，其中真实 HTTP 用例明确标记 loopback 需求。KC-01 的实例隔离已覆盖；KC-03 覆盖本地快照原子发布、陈旧/无效更新、未知主体、过期及供应失败；KC-06 覆盖慢凭据获取/签名、取消和传输失败不重发，实际业务响应丢失/历史一致性继续由既有 `business_history`、`recovery` 验证。这些本机用例不证明系统权威链、真实安全通道或密钥轮换，KC-02/04/05/07/08 的完整系统验收仍待后续阶段。保留 `not_run`、失败证据和资源报告，不把接口可编译当作生产接入通过。

## 8. 源码核对入口

- `src/kernel/klog/src/auth.rs`、`network/client.rs`、`network/server.rs`、`rpc/`、`health.rs`：现有认证、传输和探测。
- `src/kernel/klog_daemon/src/main.rs`、`config.rs`、`identity.rs`：当前装配与身份绑定。
- `src/kernel/buckyos-api/src/device_identity.rs`：系统身份材料路径与命名 DID。
- `src/kernel/sys_config_service/src/main.rs`：配置服务当前 provider。
- 同级 cyfs-gateway 仓库的 `src/components/cyfs-gateway-lib/src/tunnel.rs`、`tunnel_mgr.rs`：隧道接口；复用接口不代表已满足本设计的全部身份上下文要求。

阶段 A 只抽取独立库接口并保留 daemon 的既有配置和协议，公开文档仍准确标记 klog 未安装；没有新增系统 CLI、SDK、前端、运行配置或 `buckyos_admin` 操作步骤，因此不修改对外文档和随系统分发的操作 skill。
