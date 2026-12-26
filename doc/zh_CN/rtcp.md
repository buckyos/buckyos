# rtcp：基于 DID 的 TLS

rtcp 是 cyfs-gateway 实现的设备间隧道协议，BuckyOS 里设备之间的连接几乎都走它。它做的事和 TLS 相近：认证对端、协商密钥、加密传输；不同的是身份不来自 CA 签发的域名证书，而来自 DID（去中心化标识符）和所有者签名的设备文档，并且它能让 NAT 后面的设备被访问。本文讲 rtcp 要解决的问题、连接模型、握手和认证的要点、与 TLS 的比较，以及 BuckyOS 在哪些地方用它。读者是想理解 BuckyOS 网络安全模型的贡献者和第三方开发者。协议的完整规格见 cyfs-gateway 仓库的 [RTCP v4 协议与实现](https://github.com/buckyos/cyfs-gateway/blob/main/doc/rtcp/rtcp.md)，本文只讲要点。

rtcp 是 Reverse TCP 的缩写，与 RFC 里的 Real-time Transport Control Protocol 无关。

## 要解决的问题

BuckyOS 的一个 Zone（一个用户或一个家庭的设备集合）通常由几台在家庭网络里的设备组成，再加上公网上的 SN（Super Node，协助访问的公网节点）。设备之间要互相调用服务，外网的浏览器要访问 Zone 的页面。这里有三个问题：

- 身份。Zone 内的设备没有 CA 签发的证书，也不应该依赖 CA：设备的身份是 DID，可信的是 Zone 所有者签名的设备文档。需要一种认证方式，直接用设备文档里的公钥证明“对端就是这台设备”。
- 可达性。设备在 NAT 后面，外面连不进来。需要让只能主动向外连接的设备，也能“被访问”。
- 中继下的安全。连不通时要经 SN 中继，但中继不应该看到明文，也不应该能冒充任何一端。

rtcp 的回答是：两台设备之间先建立一条用 DID 双向认证的长连接（tunnel），之后每个业务流单独建一条加密连接；需要从外面访问时，由已经连出去的一端按对方的请求“回连”；中继只转发一条底层连接，外层的 rtcp 握手和加密在两端之间完成。

## 连接模型

rtcp 有两种连接：

- tunnel：一条长期存在的控制连接，承载握手、心跳（`Ping`/`Pong`）和打开业务流的请求（`Open`/`ROpen`）。同一对设备经同一条路径（直连，或经同一个中继）只保持一条 tunnel，按双方的设备公钥和路径复用。
- stream leg：每个业务流（TCP 流或数据报）新建一条 TCP 连接，第一包是带流编号的 `HelloStream`，之后用为这个流单独派生的密钥加密。

关键在于业务流的连接总是由 tunnel 的发起方建立：

```mermaid
sequenceDiagram
    participant A as 设备 A（NAT 后，发起 tunnel）
    participant B as 设备 B（可被连接，如 SN）
    A->>B: TCP 连接 + 握手，建立 tunnel
    Note over A,B: tunnel 保持在线
    B->>A: ROpen（经 tunnel）：请打开流 X，目标端口 80
    A->>B: 新建 TCP 连接，首包 HelloStream(X)
    Note over A,B: 流 X 加密传输，A 侧按规则把它交给本机的服务
    A->>B: Open（经 tunnel）：我要打开流 Y
    A->>B: 新建 TCP 连接，首包 HelloStream(Y)
```

B 想访问 A 时发 `ROpen`，由 A 回连，这就是“Reverse TCP”：A 在 NAT 后面也能被访问，只要它事先连上 B 并保持这条 tunnel。A 想访问 B 时发 `Open`，再自己连过去。方向错了（被动一方收到 `ROpen`）会明确返回错误。

tunnel 建立成功只表示双方已经认证并确认了密钥；每个业务流仍要单独经过方向、配额、授权和目标连接的检查。

### URL 形式

在 cyfs-gateway 的 tunnel 框架里，rtcp 连接用 URL 表示（框架本身见[内核：cyfs-gateway](kernel-gateway.md)）：

```text
rtcp://<设备 DID 或主机名>[:端口]/<目标>
rtcp://<百分号编码的 bootstrap URL>@<设备 DID 或主机名>[:端口]/<目标>
```

端口省略时用对端设备文档里的 `rtcp_port`，没有时是 2980。第二种形式先按 bootstrap URL 建立一条底层连接（例如经 SN 中继到目标设备），再在它上面和目标设备做 rtcp 握手。中继看到的只有明文的握手元数据和之后的密文。之后的业务流也走同一种 bootstrap 方式，不会退回直连。

## 身份：对端是谁

rtcp 对一个对端同时记三样东西：

- 逻辑 DID：调用方要连的名字，或对方在握手中声明的名字，例如 Zone 内的设备名；
- 规范设备 DID：由对方实际使用的 Ed25519 公钥得到的 `did:dev`，tunnel 的复用和持钥证明都用它；
- 信任来源：这个“名字到公钥”的对应是从哪里得来的。

信任来源有几种：直接用 `did:dev` 寻址（公钥就在 DID 里）；本机或 Zone 的可信记录；DID 方法的权威来源；以及默认关闭的 DNS TXT 引导记录。业务规则可以按信任来源决定权限，例如只凭公钥（`did:dev`）连进来的对端，不会继承具名设备的所有者或 Zone 权限。

### 主动连接时如何得到对方公钥

默认要求 `authority_current`：先查本机和 Zone 的可信记录（在 BuckyOS 里，Zone 的记录由 system-config 经本机 3180 端口提供）；有回答就以它为准，包括“不存在”或“已吊销”这样的否定回答；没有回答时，向该 DID 方法的权威来源查询，结果必须带权威证据。普通 DNS TXT 记录永远排在 DID 方法的权威来源之后；只有显式开启 `dns_txt_bootstrap` 且权威来源确实不可达时，才会用 TXT 里的 `DEV=`/`PKX=` 提示，并标注为非权威。

### 被动接受时如何准入

对方在握手中带上所有者签名的设备文档。接收方先用文档里的公钥验证对方的签名，再用名字解析库验证这份文档。这一步只用本机已经验证过的缓存和 Zone 的记录，不为一次来访的握手向 DID 方法的权威来源发请求，以免任何人都能借握手让节点对外查询。验证通过后，按配置的关系档位决定是否接受：

| `named_min_relation` | 要求 |
| --- | --- |
| `same_zone` | 文档的所有者与本机相同，文档里的 Zone 也与本机相同 |
| `known_owner` | 文档验证成功，且带有可信的所有者文档证据 |
| `any` | 文档验证成功即可，不限关系 |

文档被明确否定（例如已被新版本取代、已吊销）的对端直接拒绝。不带设备文档的对端，以及本机暂时无法验证其文档的对端（例如本机没有任何记录、第一次来访的外 Zone 设备），按匿名处理，默认拒绝（`anonymous: reject`）；显式允许时只按它证明持有的公钥接受，不带所有者和 Zone 信息。

接受之后，如果后台向权威来源确认发现设备文档已被新版本取代或被否定，会关闭这个身份的已有 tunnel，并拒绝它之后的连接。同一个规范设备 DID 在同一时刻只能对应一个已验证的逻辑名字，防止一把钥匙冒用两个设备名。

## 握手与加密

一次 tunnel 握手在 TCP 连接建立后交换四个包：

1. `Hello`（明文）：发起方的 DID、监听端口、可选的设备文档 JWT，以及一个 EdDSA 签名的令牌。令牌的 `aud` 是 `buckyos-rtcp-v4-hello`，内容包括双方的名字、对方的规范设备 DID、一次性 X25519 公钥、签发时间（有效期不超过 60 秒）和随机数。
2. `HelloAck`（明文）：响应方用自己的设备密钥签名的令牌（`aud` 为 `buckyos-rtcp-v4-ack`），带上自己的一次性 X25519 公钥，并绑定它所回应的那个 `Hello`。
3. `HelloAckConfirm`（第一条加密记录）：发起方用协商出的密钥加密回显响应方的挑战，证明双方得到了同一把密钥。
4. `TunnelResult`（加密）：响应方完成准入检查后返回是否接受。发起方只有收到“接受”才认为 tunnel 建立成功。

密钥派生的要点：

- 双方的一次性 X25519 公钥做 ECDH，得到共享秘密，再用 HKDF-SHA256 派生控制通道的密钥和 IV。派生输入里包括双方的逻辑 DID、规范设备 DID、两个一次性公钥和两个随机数，所以名字、密钥、角色或握手实例任何一项不同，都得到不同的密钥。
- 每个业务流用控制通道密钥和流编号再派生一把独立的密钥，业务流不直接用控制通道的密钥。
- 记录层是 AES-256-GCM，单条记录明文最多 16 KiB，两个方向使用不同的 nonce 序列。
- 每把密钥有用量上限：控制通道每方向最多 2^24 条记录或 4 GiB、24 小时；业务流每方向最多 2^20 条记录或 1 GiB、24 小时。tunnel 到期或流编号用尽后，双方关闭旧 tunnel，下次重新握手得到新密钥，不做原地换钥。

数据报（UDP 语义）在加密流内按长度分帧传输，单个最大 65507 字节；它是在流上模拟的消息，不保留 UDP 丢包、乱序的语义。

### 选择 IP

对方有多个地址时，rtcp 用名字解析库给出的候选 IP（按本机记录的 RTT 和失败历史排序），像 Happy Eyeballs 一样并发尝试：第一个立即开始，之后每 250 毫秒再启动一个，先完成握手的胜出。之后的业务流优先用上次成功的地址，同样并发竞速。

### 保活

tunnel 定期发 `Ping`，收不到匹配的 `Pong` 就关闭并移除；配置为长期保持（`keep_tunnel`）的 tunnel 连续失败若干次后会重建。本端发起、长时间没有业务流的 tunnel 会被关闭。

## 每个业务流单独授权

tunnel 认证只回答“对端是谁”，不等于允许它访问任何服务。每个业务流在转发前都要经过 rtcp 协议栈上的 process chain 规则（cyfs-gateway 的规则语言），规则能看到：

- `source_device_id`、`source_canonical_device_id`：对端的逻辑 DID 和规范设备 DID；
- `source_identity_trust`：信任来源；
- `source_zone_relation`：`same_zone`、`cross_zone` 或 `unknown`；
- `dest_host`、`dest_port`、`protocol`、`stream_purpose`：对方要连的目标和流的类型；
- 底层连接的源 IP 和端口。

业务流交给 HTTP 服务时，网关把握手认证出的对端 DID 和信任来源带给 HTTP 服务；客户端自己发的同名请求头不能伪造它。

## 与 TLS 的比较

| | TLS（Web PKI） | rtcp |
| --- | --- | --- |
| 身份 | 域名，由 CA 签发证书 | DID，设备文档由所有者签名 |
| 信任根 | 系统内置的 CA 列表 | 所有者公钥、Zone 的可信记录、DID 方法的权威来源 |
| 认证方向 | 通常只认证服务器 | 双向，双方都用设备密钥签名 |
| 密钥交换 | ECDHE | 一次性 X25519，HKDF-SHA256 派生 |
| 记录加密 | AES-GCM、ChaCha20-Poly1305 等，可协商 | 固定 AES-256-GCM，不做算法协商 |
| 连接方向 | 客户端连服务器 | 一端保持 tunnel 后，另一端可以请求它回连，NAT 后的设备也能被访问 |
| 多路复用 | 每条连接一个会话 | 一条控制 tunnel，每个业务流一条新连接、一把派生密钥 |
| 经中继 | 不涉及 | 支持先经中继建立底层连接，中继只看到握手元数据和密文 |
| 身份隐私 | TLS 1.3 加密证书 | 不提供：`Hello`、`HelloAck` 和设备文档都是明文 |
| 吊销 | CRL、OCSP | 文档有新版本或被权威否定时关闭已有 tunnel；没有定时吊销轮询 |

rtcp 不是要替代对外的 HTTPS。浏览器访问 Zone 仍然用标准 TLS 和公开 CA 的证书；rtcp 用在设备与设备之间，以及把外部的 TLS 流量送进 NAT 后的设备。

## 已知的限制

以下是当前实现明确接受的风险：

- `HelloStream` 没有额外的消息认证。知道一个未完成流编号的链路上的攻击者可以抢占它，但只能造成拒绝服务，读不到也伪造不了业务数据。
- 没有经过认证的关闭记录。记录边界上的连接关闭被当作正常结束，尾部截断与正常关闭无法区分。
- 不提供身份隐私，链路上的观察者能看到双方的 DID 和设备文档。
- 握手包的长度上限是 64 KiB，过大的设备文档无法放进 `Hello`。
- 不做后台定时吊销轮询。一台设备被吊销后如果不再连接本节点，它已有的 tunnel 只能靠心跳、到期轮换或按需的权威确认来清理。

## BuckyOS 在哪里用 rtcp

- 每个节点的 cyfs-gateway 都有一个 rtcp 协议栈 `node_rtcp`，端口来自设备文档（默认 2980），身份是本机的设备 DID。它拒绝匿名对端，具名对端至少要 `known_owner`。
- Zone 内的服务调用：本机 NodeGateway（`127.0.0.1:3180`）把请求经 rtcp 转到提供服务的节点。路由表里的直连候选是 `rtcp://<节点名>.<Zone 主机名>/`，经 SN 或经 ZoneGateway 中继的候选用 bootstrap 形式，到目标节点的 rtcp 仍是端到端的。服务协议因此可以是明文 HTTP。
- 长期保持的 tunnel：接入方式不是固定公网 IP（`wan`）的节点，在 Zone 配了 SN 时与 SN 中继保持一条 tunnel；OOD 之间也保持 tunnel，普通节点与最多两个 OOD 保持 tunnel。SN 靠这条 tunnel 以 `ROpen` 把外部访问送进来。
- 外网访问：节点的网关向 SN 报告已有自己的证书后，SN 收到发往 Zone 域名的 HTTPS 时不解密，经 rtcp 把原始 TLS 流量送到节点的 443 端口，由节点终止 TLS；HTTP 送到 80 端口。报告之前的情形见[内核：cyfs-gateway](kernel-gateway.md)的“SN 中继”一节。`node_rtcp` 的规则规定，Zone 以外的对端（包括 SN）只能访问 80 和 443。
- 服务看到的设备身份：NodeGateway 把 rtcp 认证出的对端设备 DID 和信任来源写进 `X-Cyfs-Rtcp-Device`、`X-Cyfs-Rtcp-Trust` 请求头，并先删除客户端自带的同名头。
- 跨 Zone 访问时，系统服务经本机 `127.0.0.1:3186` 的 SOCKS5 出口访问其它 Zone 的 80 端口，由对方网关按自己的准入规则决定是否接受。
- Node Executor：其它节点经 rtcp 访问本机 3184 端口时，规则按 `source_device_id` 查白名单。
- 直连证据：node-daemon 向本机网关查询 rtcp 隧道的状态，作为网络观测上报，调度器据此判断两个节点之间能否直连。

### 跨 Zone 直连

网关先尝试复用已有隧道。需要直连对方 Zone 时，网关根据默认入口设备签名文档里的[接入方式](flow-boot.md#接入方式与域名)选择地址。若对方配置了 SN，且入口设备明确声明 `net_id = "nat"`，域名的 IPv4 地址通常指向 SN 中继。网关跳过没有签名文档佐证的 IPv4，仍会查询 AAAA，尝试可用的公网 IPv6。无论选中哪个地址，对端都要证明自己持有目标设备的密钥。

仅配置 SN、接入方式未知或只做了 rtcp 端口映射的 Zone 仍按原规则尝试直连。没有直连候选或握手失败时，跨 Zone 客户端改用 HTTPS。只要 HTTPS 可用，客户端就按目标主机名对 rtcp 重探做退避。连续失败后，等待时间依次在 5–6、10–12、20–24 分钟内随机选取，从第四次起每次为 25–30 分钟。

退避期满后的下一次请求触发后台探测。同一个客户端对同一目标一次只发一个 `HEAD /`，经 SOCKS 入口走 rtcp，不带业务令牌、请求体或原请求路径，也不跟随重定向。触发探测的请求和探测期间的其他请求都直接走 HTTPS。探测收到任意 HTTP 响应后，客户端清除退避，后续请求优先走 rtcp。两条路径都失败时，下一次请求可以立即再试 rtcp。

## 中继的扩展（规划）

> **规划：** 当前中继只有显式的一跳形式：调用方在 URL 里写明先经哪个中继。cyfs-gateway 仓库里有一份 [RTCP Overlay 对等隧道网络设计草案](https://github.com/buckyos/cyfs-gateway/blob/main/doc/rtcp/rtcp%20rely.md)，设想让任意节点都能当中继、支持透明中转和多跳路径，并让 SN 从“唯一的中继”变成普通的对等节点之一。这些都还没有实现。

## 对应实现

- cyfs-gateway 的 `src/components/cyfs-gateway-lib/src/rtcp/rtcp.rs`：身份解析、握手、tunnel 管理、`Open`/`ROpen`、IP 竞速
- cyfs-gateway 的 `src/components/cyfs-gateway-lib/src/rtcp/package.rs`：控制包格式与解析
- cyfs-gateway 的 `src/components/cyfs-gateway-lib/src/rtcp/stream_helper.rs`：`HelloStream` 等待与交接
- cyfs-gateway 的 `src/components/cyfs-gateway-lib/src/rtcp/datagram.rs`：数据报分帧
- cyfs-gateway 的 `src/components/cyfs-gateway-lib/src/aes_stream.rs`：AES-256-GCM 记录层与密钥用量上限
- cyfs-gateway 的 `src/components/cyfs-gateway-lib/src/stack/rtcp_stack.rs`：rtcp 协议栈的配置、准入与每个业务流的授权
- buckyos-base 的 `src/name-client/`：IP 解析与排序、设备文档验证
- `src/rootfs/etc/boot_gateway.yaml`：BuckyOS 的 `node_rtcp` 协议栈与规则、`X-Cyfs-Rtcp-Device` 请求头
- `src/kernel/node_daemon/src/boot.rs`：长期保持的 tunnel 目标、跳过 Zone 记录解析的名单
- `src/kernel/node_daemon/src/gateway_tunnel_probe.rs`：查询隧道状态
- `src/kernel/scheduler/src/zone_route_builder.rs`：生成直连与中继的 rtcp URL
- `src/kernel/node_daemon/src/sn_zone_info.rs`：哪些设备与 SN 保持 tunnel
- `src/kernel/buckyos-api/src/cross_zone_client.rs`：跨 Zone 调用先走 3186 出口的 rtcp、不通时改用 HTTPS

cyfs-gateway 仓库里的相关文档：[RTCP v4 协议与实现](https://github.com/buckyos/cyfs-gateway/blob/main/doc/rtcp/rtcp.md)、[HTTPS + RTCP 过渡节点快速部署](https://github.com/buckyos/cyfs-gateway/blob/main/doc/rtcp/rtcp_https_transition_quickstart.md)。

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [SN（Super Node）](../../design/arch/gateway/SN.md)
- [服务的多链路选择](<../../design/arch/gateway/服务的多链路选择.md>)
