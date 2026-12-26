# 协议层：自由互联网

BuckyOS 的协议层让一个 Zone 有可验证的身份、属于所有者的名字，以及能从公网访问的入口。它由三组协议组成：DID 回答“你是谁、用哪把密钥”，BNS 回答“名字归谁、名字下挂着哪些文档”，rtcp 回答“连上的是不是那台设备”。读者是第一次接触 BuckyOS 的工程师和第三方开发者。读完后你应该知道：系统里各类主体的 DID 长什么样，DID 文档放在哪里、怎样解析和验证；BNS 现在由哪些部分组成，名字怎样注册；SN 在其中做什么、不做什么；以及哪些已经实现，哪些还是规划。

## 信任从哪里来

一台家里的设备要在公网上被访问，通常要用到 DNS 服务商、CA 证书，在 NAT 后面时还要一个转发服务。BuckyOS 仍然使用这些服务，但信任根是所有者自己的密钥：

- 每个主体（所有者、Zone、设备、用户、Agent、应用）都有一个 DID。解析 DID 得到一份 DID 文档，文档里有公钥。
- 文档由所有者的密钥签名。文档从哪里取来（BNS、HTTPS 网站、DNS、SN、本地缓存）不重要，客户端只要能验签，就能判断文档是不是所有者发布的。
- 名字以及“名字现在由谁控制”记在 BNS 的智能合约上。
- 连接一台设备时，用设备的密钥完成握手（rtcp），而不是只相信 DNS 和 CA。

中心化服务仍然参与发现、加速和转发。按这个设计，它们能让请求失败，但不能让客户端接受伪造的文档。目前有两处例外，都和 SN 有关，见后文“SN 的角色”。

## 整体结构

```mermaid
flowchart LR
    N["名字<br/>did:bns:alice<br/>did:web:home.example.com"] --> R["解析器<br/>name-client"]
    R --> S1["BNS 合约<br/>（经 BNS 解析服务）"]
    R --> S2["Zone 的解析器<br/>/1.0/identifiers/"]
    R --> S3["HTTPS .well-known"]
    R --> S4["DNS TXT / SN"]
    S1 & S2 & S3 & S4 --> V["验证<br/>所有者签名、时间、吊销"]
    V --> D["可信的 DID 文档<br/>owner / zone / device / agent / app"]
    D --> U1["rtcp 连接设备"]
    D --> U2["登录与跨 Zone 授权"]
    D --> U3["安装应用、校验内容"]
```

| 层 | 回答的问题 | 主要实现 |
| --- | --- | --- |
| DID 与 DID 文档 | 这个主体是谁，它的公钥是什么，文档是谁签的 | buckyos-base 仓库的 `name-lib`（DID 与文档类型）、`name-client`（解析与验证） |
| BNS | 名字归谁，名字下每类文档的当前版本是什么 | cyfs-gateway 仓库的 BNS 合约与 `bns-*` 组件；SN 的 BNS 代理 |
| rtcp | 连上的对端是否持有某台设备的私钥 | cyfs-gateway 仓库的 rtcp 实现 |

## DID：身份

DID（Decentralized Identifier，去中心化身份标识）是 W3C 的标准格式 `did:<方法>:<标识>`。BuckyOS 用到三种方法。

### 三种 DID 方法

| 方法 | 例子 | 含义 |
| --- | --- | --- |
| `did:bns` | `did:bns:alice`、`did:bns:ood1.alice` | BNS 上的名字。名字可以分级，`ood1.alice` 是 `alice` 的子名字 |
| `did:web` | `did:web:home.example.com`、`did:web:ood1.home.example.com` | W3C 的 did:web：名字就是域名，文档通过 HTTPS 获取 |
| `did:dev` | `did:dev:<公钥 x>` | 设备公钥本身（Ed25519 公钥 x 坐标的 base64url 编码） |

前两种是名字类 DID：要经过一次解析才能得到公钥，公钥可以轮换，名字不变。`did:dev`（以及 `did:key`）是密钥类 DID：名字就是公钥，不需要也不能解析，解析器会直接拒绝这类输入。

两类各有用处。名字类 DID 让人可以长期引用一个主体，而它背后的设备、密钥、地址都可以更换；密钥类 DID 让连接的双方确认“对面持有的就是这把私钥”。所以设备的 DID 文档以名字类 DID 为 `id`（例如 `did:web:ood1.test.buckyos.io`），文档里默认公钥对应的 `did:dev:<x>` 用在 rtcp 握手和设备向 SN 登录这类需要证明持钥的地方。

用户在界面或命令行里输入的友好名字由 `DID::from_friendly_name` 补全：一段或两段（`alice`、`app1.alice`）按 BNS 名字处理，三段及以上（`app1.example.com`）按域名处理。

### 主体与它们的 DID

Zone 的 DID 取决于激活方式：

- 用在 SN 注册的 BNS 名字激活：所有者是 `did:bns:alice`，Zone 的 DID 也是 `did:bns:alice`，同一个名字下分别挂所有者文档和 Zone 文档。浏览器访问地址是 `alice.web3.buckyos.ai`。
- 用自有域名激活：所有者仍是 `did:bns:alice`，Zone 的 DID 是 `did:web:home.example.com`。
- 不用 SN 和 BNS，在本机直接开通单 OOD 的 Zone（`buckyos provision activate --domain <域名>`）：所有者和 Zone 的 DID 都是 `did:web:<域名>`。这条路需要一个固定的公网域名。

Zone 里的其他主体都是 Zone DID 的子名字：

| 主体 | DID 的构成 | 例子 | 私钥在哪里 |
| --- | --- | --- | --- |
| 所有者 | 激活时选的名字 | `did:bns:alice` | 由助记词派生，所有者自己保管；激活页要求备份助记词。同一组助记词还派生一个 EVM 地址，用来持有 BNS 名字 |
| Zone | 所有者的名字，或自有域名 | `did:bns:alice`、`did:web:home.example.com` | 没有单独的私钥，Zone 文档由所有者签名 |
| 设备（节点） | `<设备名>.<Zone>` | `did:bns:ood1.alice` | 在设备上生成，保存在设备本地运行时目录的 `security/` 下 |
| Zone 内的其他用户 | `<用户名>.<Zone>` | `did:web:bob.test.buckyos.io` | 创建账号时由 Zone 生成并保存 |
| Agent | `<Agent 名>.<Zone>` | `did:bns:jarvis.alice` | 保存在 system-config 的 `users/<owner>/agents/<agent_id>/key`。Agent 的运行时读不到它，需要签名时调用 control-panel 的 `agent.sign_app_doc` 代签，每次签名都记日志 |
| 应用 | `<应用名>.<发布者>` | `did:bns:demo.tester` | 发布者 |

Agent 的 DID 和承载它的应用不是一回事：Agent 有自己的 DID 和密钥，`AgentSpec` 把它绑定到某个应用实例上运行（见 `src/kernel/buckyos-api/src/app_schema.rs`）。Agent 换节点、换运行时，DID 不变。

### DID 文档

一个名字下可以挂多份文档，用文档类型（`doc_type`）区分。查询时总是给出“DID + 文档类型”：

| 文档类型 | 内容 | 代码里的类型 |
| --- | --- | --- |
| `owner` | 所有者：名字、显示名、头像、公钥、绑定的 Zone（`binded_zone_list`）、钱包地址 | `OwnerDocument` |
| `zone` | Zone：所有者、OOD 列表、访问域名、SN、各设备的精简文档 | `ZoneDocument` |
| `boot` | Zone 启动用的最小信息：OOD 列表、SN、所有者、过期时间。为放进 DNS TXT 记录而尽量精简 | `ZoneBootDocument` |
| `device` | 设备：所属 Zone 和所有者、公钥、设备类型、网络类型（`net_id`）、rtcp 端口 | `DeviceDocument`、`DeviceMiniDocument` |
| `info` | 设备运行时上报的信息：IP 列表、CPU、内存等。不签名、不验证 | `DeviceInfo` |
| `user` | 用户的公开资料，和 `owner` 文档合并后展示 | `UserProfile` |
| `agent` | Agent：所有者、公钥、联系方式、对外服务端口 | `AgentDocument` |
| `app` | 应用的元数据文档 AppDoc | `AppDoc` |

`AppDoc` 定义在 `src/kernel/buckyos-api/src/app_doc.rs`，其余类型定义在 buckyos-base 仓库的 `src/name-lib/`。受早期命名的影响，仓库里不少地方把它们叫作 `OwnerConfig`、`ZoneConfig`、`DeviceConfig`；它们是 DID 文档，不是普通的运行配置。

文档的格式遵循 W3C DID 文档：`@context` 里有 `https://www.w3.org/ns/did/v1` 和 BuckyOS 自己的上下文，公钥写在 `verificationMethod` 里（类型 `Ed25519VerificationKey2020`，默认 key 的 id 是 `#main_key`），另有 `iat`（签发时间）和 `exp`（过期时间）。文档可以是 JSON，也可以是用 EdDSA 签名的 JWT。需要在不可信渠道上传播的文档都用 JWT。解析器按 `iat` 区分同一份文档的新旧版本（BNS 合约另有自己的递增版本号）。

### 解析

BuckyOS 的系统服务和 cyfs-gateway 用同一个解析器：buckyos-base 仓库的 `name-client`，入口是 `resolve_did(did, doc_type)` 及带选项的 `resolve_did_ex`。它按下面的顺序找答案：

1. 本机 locker：本机管理员或测试框架写入的固定答案，作用类似 `/etc/hosts`。
2. Zone locker：本 Zone 的解析器，地址是本机 NodeGateway `127.0.0.1:3180`。对 Zone 自己的名字，它的回答是最终的；对 Zone 外的名字，除非 Zone 的管理侧在 system-config 的 `resolver/cache/` 下为它登记了答案，否则回答“没有意见”，解析器继续往下查。`user` 类型的公开资料是例外，它替 Zone 内去对方的 Zone 取，见下文。
3. 本地缓存。
4. 按 DID 方法注册的来源，分三档：权威（authority）、受信（trust）、普通（normal）。权威来源的回答直接采纳；普通来源只提供候选，必须验证通过才采纳。默认不注册受信来源。`owner` 类型的文档只向权威来源查询，不用普通来源。

默认的来源注册如下（`name-client` 的 `register_default_sources`）：

| DID 方法 | 权威来源 | 普通来源 |
| --- | --- | --- |
| `did:bns` | BNS 解析服务（`BnsProvider`，地址取 `machine.json` 的 `bns_host`，默认 `bns.buckyos.ai`） | 名字在 web3 桥接域名上的 HTTPS 发布面，以及上一级名字所在主机的解析接口；DNS TXT（只在本 Zone 启动时使用）；SN 的解析接口（配置了 `web3_bridge.sn` 时） |
| `did:web` | 域名上的 HTTPS 发布面，以及上一级名字所在主机的解析接口（`WebProvider`） | DNS TXT（只在本 Zone 启动时使用）；SN 的解析接口（配置了 `web3_bridge.sn` 时） |
| `did:dev`、`did:key` | 不注册，不解析 | — |

各方提供文档用同一套 HTTP 接口，它对齐 W3C DID Resolution：

```text
GET /1.0/identifiers/<did>?type=<doc_type>    解析接口，返回 DID Resolution 信封
GET /.well-known/did.json                      did:web 兼容入口，返回默认类型的文档
GET /.well-known/<doc_type>.json               按类型取文档（BuckyOS 扩展）
```

解析接口的信封里，`didDocumentMetadata.buckyos.documentStatus` 给出状态：`active`、`missing`（权威方明确回答从未发布）、`revoked`、`expired`、`migrated` 等。状态码也有约定：`200` 表示有文档；`404` 带 `missing` 是权威的否定回答；`410` 表示已吊销或已删除（`revoked`、`tombstoned`）；`503` 表示这个解析器对该名字没有意见，客户端应该换别的来源；`did:dev` 这类密钥类 DID 返回 `400`；带 `versionId` 或 `versionTime` 的历史版本查询，不支持的一方返回 `501`，不会拿当前版本冒充历史版本。

每个 Zone 都运行一个这样的解析器。它挂在 system-config 服务上（`src/kernel/sys_config_service/src/zone_did_resolver.rs`），通过 ZoneGateway 对外提供，数据来自 system-config：所有者和用户文档在 `users/<user>/doc`，用户的公开资料（`user` 类型）是 `users/<user>/profile` 里公开的字段，设备在 `devices/<name>/doc` 和 `devices/<name>/info`，Agent 文档从 `users/<owner>/agents/<agent_id>/spec` 里的 `AgentSpec` 取出，Zone 文档来自 `boot/config`。可以在任何一个节点上直接查询：

```bash
curl 'http://127.0.0.1:3180/1.0/identifiers/did:web:test.buckyos.io?type=zone'
curl 'http://127.0.0.1:3180/1.0/identifiers/did:web:ood1.test.buckyos.io?type=device'
```

### 验证

解析器对每份候选文档单独做验证，不因为“来自某个服务”就信任它：

- 权威和受信来源的回答免验签，但仍检查身份、时间和已知的吊销状态。
- 普通来源的文档必须是 JWT，必须声明 `owner`，且 `owner` 必须等于“期望的所有者”。期望的所有者优先取权威来源给出的所有者绑定；对 `did:bns`，权威来源没有给出时退到上一级名字：`did:bns:ood1.alice` 的所有者应当是 `did:bns:alice`。`did:web` 没有这条退路。文档不能以自己为所有者给自己建立信任。普通来源的文档与权威来源公布的最新哈希完全相同时，不再验签。
- 验签用的是文档签发时所有者的密钥，包括已经轮换掉的历史密钥。所以所有者换了密钥，旧文档仍能验证。
- Zone 托管签名：Zone 的直接子名字（例如 `did:bns:g1.alice`）的文档也可以由这个 Zone 的 OOD 签名，签名设备的文档必须与 Zone 同一个所有者、同一个 Zone。信任链是：所有者 → 所有者签发的 OOD 设备文档 → 子名字文档。这样 Zone 可以替它托管的群等子名字签发文档，而不必每次动用所有者私钥。
- `info` 类型（设备运行时信息）不签名，也不验证，只从 locker 和本地缓存取，只在 Zone 内共享。

验证结果会记录文档来自哪个来源、是否签名、依赖了哪些上级文档。验证只说明“这份文档是所有者发布的”；对端是否真持有文档里的私钥，要由业务另做证明，例如 rtcp 握手。

Zone 解析器提供的 Agent 文档是未签名的 JSON。`did:web` Zone 的解析接口就是权威来源，别的 Zone 可以直接采纳；`did:bns` Zone 的 Agent 文档不发布到 BNS，经普通来源取到的未签名文档通不过验证，所以别的 Zone 目前解析不了 `did:bns:<Agent 名>.<所有者>`。

节点启动是一个例外，它不在线解析所有者文档。激活时写下的 `$BUCKYOS_ROOT/etc/node_identity.json` 记着所有者公钥和 Zone DID，这是节点的信任根。启动时从网络（包括 DNS TXT）拿到的 Zone 文档候选，必须是 JWT 且能用这把本地公钥验签通过才会被接受；更新所有者文档要走维护流程。启动流程的细节见 [内核流程：启动引导](flow-boot.md)。

### 公开资料与 DID Object

联系人、群成员列表等地方展示一个人时，显示名和头像先看 `user` 类型的公开资料，没有再看 `owner` 文档。`owner` 文档里的显示名是激活时写的，Zone 不能替所有者重签，改名和换头像只能经公开资料传出去。Desktop 和 msg-center 按这个顺序取；`name-client` 的 `resolve_user_profile` 也合并两者并标明每个字段来自哪里，但它以 `owner` 文档优先。

公开资料由用户所在的 Zone 发布。解析器回答资料时写上回答的时刻作为 `iat`，`name-client` 靠它比较新旧，不带 `iat` 的文档不收。别的 Zone 的服务和浏览器只问自己 Zone 的解析器，由它去对方的 Zone 取：主机名按对方 DID 绑定的 Zone 算出，请求 `https://<主机>/1.0/identifiers/<did>?type=user`，带 `BuckyOS-Resolve-Proxied: 1` 头，对方见到这个头就不再转取。只接受 `200`、`active`、文档 id 等于所查 DID 的回答，按 `UserProfile` 只保留已知字段。真实性来自对方主机的 HTTPS，资料只用来展示，不参与任何校验。取到的资料在内存里缓存 10 分钟；对方明确回答没有资料的也记 10 分钟；对方暂时不可达时旧资料最多再用 24 小时，其间每分钟最多重试一次。什么都取不到时照旧回答“没有意见”。所以一个人换了头像，别的 Zone 最长约 10 分钟后看到，msg-center 的联系人目录另有 10 分钟缓存。

路径型的 `did:web`（例如 `did:web:myhome.com:devices:cam01`）可以标识任意对象。它的 DID 文档叫 DID Object Card，指向一份 DID Object Profile。Profile 用 W3C Web of Things 描述的一个受限子集声明对象有哪些属性、动作和事件。`name-lib` 提供 Card 和 Profile 的类型，`name-client` 提供客户端 `DIDObjectClient`。命令行的 `buckyos obj read` 直接用 HTTP 取 Card 和 Profile 并展示，`buckyos obj call` 把动作交给 Agent 工具 `xcall`。

Agent 的 `read` 和 `xcall` 复用同源 HTTP 连接，每次操作仍重新获取 Card 和 Profile。内置工具和独立工具都按请求目标决定是否附带当前会话。独立工具使用父进程提供的 HTTP 节点网关时，按配套的 Zone 文档识别本区 HTTPS 域名。外部表单不携带本区会话，客户端也不会自动跟随重定向。

当 Agent 所在节点是默认 ZoneGateway，且应用子域与本机网关登记的信息一致时，Agent 可以直接连接该网关的 HTTPS 端口。请求仍使用原应用域名，并校验该域名的证书。网关信息缺失时走普通 HTTPS 路径。本地连接建立失败时，读取请求可以回到普通路径。动作 POST 不自动重发。

> **规划（部分实现）：** DID Object Protocol 仍是草案。已经实现的是 Card 与 Profile 的解析、按声明读取属性和调用动作，Profile 里可以声明事件和索引能力（Index Trait）。订阅事件的接口只在 `agent-did-object-lib` 库里，还没有接到服务或命令上；`buckyos obj read` 读取时还不验证 Card 的签名。

## BNS：去中心的名字系统

BNS 是 BuckyOS 的名字系统，地位相当于 DNS，但名字和控制权记在智能合约上。它的定位很窄：只保存不能由某个中心化服务单方面改写的事实。

- 名字是否存在、归谁、何时过期。
- 名字由哪些密钥和控制者管理。
- 名字下每类文档的当前版本、内容哈希和吊销状态。

大文档、应用包、内容本身都不放在 BNS 上；BNS 只记录它们的哈希或引用，实际内容由对象 ID 校验。

### 名字与记录

名字是类似 DNS 的标签序列：一级名字如 `alice`，子名字如 `ood1.alice`，对应 DID `did:bns:alice`、`did:bns:ood1.alice`。合约为每个名字记录：

- 名字状态：产权持有者（一个 EVM 地址）、生效的所有者（没有另行指定时就是产权持有者）、注册时间、过期时间与宽限期。名字可以续期、转让、释放。
- authority key：可以登记在名字下、用于认证和签署文档的公钥，可以轮换和吊销。
- controller 策略：把发布文档等操作授权给控制者，可按文档类型和有效期限制，例如让 SN 代用户发布文档。没有授权给控制者的操作只有所有者能做。
- 文档：每个文档类型一份当前文档和历史版本，短文档可以直接存在链上，长文档存引用和哈希；文档可以吊销。
- 别名：名字迁移到另一个名字时，解析会返回 `migrated` 和迁移目标。
- 收款目标：名字可以登记收款地址，供以后的支付和分润使用。

设备文档在 BNS 上不单独注册子名字，而是登记在所有者名字下、以设备名为文档类型的槽位里（例如 `alice` 下的 `ood1`）。BNS 解析服务收到明确带 `type=device` 的查询（如 `did:bns:ood1.alice?type=device`）时，会映射到这个槽位。

### 组成与读写路径

```mermaid
flowchart LR
    W["写入方<br/>（SN 代理、钱包）"] -- "已签名的 EVM 交易" --> SRV["bns-server<br/>/kapi/bns"]
    SRV -- "eth_sendRawTransaction" --> C["BNS 合约"]
    C -- "事件" --> IDX["bns-indexer<br/>SQLite 读投影"]
    IDX --> SRV
    SRV -- "/1.0/identifiers/" --> NC["name-client<br/>BnsProvider"]
```

- 合约（cyfs-gateway 仓库 `src/apps/bns/`）是 EVM 上的 Solidity 实现，是 BNS 唯一的真相源。写操作都是签名的 EVM 交易，合约按交易签名者判断有没有权限，不相信调用者自报的身份。
- `bns-indexer` 监听合约事件，整理成 SQLite 里的读投影。投影可以从链上数据完整重建，不是权威状态。
- `bns-server` 是读投影加交易转发：kRPC 接口 `/kapi/bns` 提供名字状态、authority key、文档、事件等只读查询，以及准备交易、转发已签名交易（`tx.submit_raw`）和查询交易状态的接口。它不持有私钥，也不解释交易内容。它同时提供 HTTP 解析接口 `/1.0/identifiers/`，只对 `did:bns` 作权威回答，也回答历史版本查询：`versionTime=T` 给出签发时间早于 `T` 的最近一版，`versionId` 按签发时间精确查一版；设备槽位的设备文档和 Zone 文档按同一时间点取，撤销线（所有者文档的 `valid_iat`、名字的 `min_document_iat`）以当前为准，被撤销的旧版本不会被选中。Zone 的解析器不保存历史，对这类查询返回 `501`，客户端转而问 BNS。msg-center 验证签名消息时先用签名设备当前的公钥，验不过、而当前文档又签发于消息之后，就取消息创建那一刻的设备文档，所以 OOD 重装、设备换了密钥以后，之前签的消息仍能验证；查不到历史版本时报暂时不可用，不拿当前公钥顶替。
- `bns-client` 是 Rust 客户端；`name-client` 的 `BnsProvider` 通过 HTTP 解析接口读 BNS。

### 注册一个名字

激活页和 BuckyOS App 注册页都会先检查用户名格式，再向 SN 查询可用性。用户名由小写英文字母、数字和连字符组成，以字母开头，不能以连字符结尾。用户名长度和白名单规则由 SN 统一判定。

在激活页注册时，流程如下。

1. 激活页生成助记词，从中派生所有者的 Ed25519 密钥和一个 EVM 地址，并要求用户备份助记词。
2. 用户用邀请码在 SN 注册账号。SN 在一笔交易里完成 BNS 名字的注册：创建名字，写入初始的所有者文档和 SN 的 controller 策略。名字的产权持有者是第 1 步的 EVM 地址；注册时不登记 authority key，所以生效的所有者也是这个地址。交易手续费由 SN 支付。交易确认之后，SN 才创建本地账号。
3. 激活提交时，节点通过 SN 的 `bns.publish_document` 接口把 Zone 文档和设备文档（JWT）发布到 BNS，所有者文档需要更新时也一并发布，并等到读投影里出现这些文档才算完成。

> **规划：** 以下能力合约已经具备或部分具备，但还没有面向用户的完整入口：用户用自己的钱包直接写 BNS（BNS 的网页管理界面目前只读）；名字转让、改名和别名迁移的用户流程；修改或撤销 SN 的发布授权；基于名字的购买收据、支付和分润（合约只有收款目标，没有收据机制）。

### 与 DNS、did:web 的关系

BNS 名字要能被普通浏览器访问，所以每个 `did:bns` 名字都对应一个 web3 桥接域名：`did:bns:alice` 对应 `alice.web3.buckyos.ai`。桥接的根域名配置在 `machine.json` 的 `web3_bridge.bns`，默认是 `web3.buckyos.ai`。它只决定 DID 和域名之间的换算，和 BNS 解析服务的地址（`bns_host`）是两个独立的配置。这些桥接域名由 SN 的 DNS 服务回答，答案来自 BNS 上的文档和设备的在线状态。

DNS TXT 记录是 Zone 启动信息的另一种载体，用来在 Zone 的 HTTP 服务起来之前拿到最小的启动材料：

```text
BOOT=<boot 文档的 JWT>;
PKX=<所有者公钥 x>;
DEV=<网关设备精简文档的 JWT>;
```

SN 回答 TXT 查询时，用 BNS 上的 `zone`、`boot` 等文档合成这些记录。`name-client` 只在本 Zone 启动时把 DNS 当作普通来源使用，拿到的内容必须用所有者公钥验签。DNS 在这里只是一个传输渠道，不是信任根。

使用自有域名时，Zone 的 DID 是 `did:web:<域名>`，Zone 文档同时发布在所有者的 BNS 名字下。域名可以交给 SN 解析、手工配置，或交给节点用 DNS 服务商的 API 代写记录。三种方式都要一条 `_pkx.<域名>` 的 TXT 记录证明域名属于这个所有者，值为 `PKX(<所有者公钥 x>)`；域名本身的解析记录，网关有固定公网 IP（`net_id` 为 `wan`）时是 A/AAAA 记录，否则 CNAME 到 SN 上的 `<所有者名>.web3.<SN 根域名>`。操作步骤见[企业部署指南](../../sdk/zh_CN/enterprise/deploy.md)的“激活”一节和 [DNS 服务商接入](../../sdk/zh_CN/enterprise/dns-providers/README.md)。

`did:web` 文档按 W3C did:web 的规则通过 HTTPS 获取：`https://<域名>/.well-known/did.json`。BuckyOS 的 ZoneGateway 在这个地址上提供 Zone 文档，在 `/.well-known/<doc_type>.json` 提供其他类型的文档；对 Zone 内的子名字（设备、用户、Agent），客户端也可以向上一级名字所在主机的 `/1.0/identifiers/` 查询。

### SN 的角色

SN（Super Node）是公网上的协助节点。现阶段它承担：

- 账号与邀请码，以及上面说的 BNS 名字注册、代付手续费的文档发布。
- web3 桥接域名和托管给它的自有域名的 DNS 权威解析。
- 类似 DDNS 的地址上报：设备定期报告在线状态和地址，SN 据此回答当前可达的地址。
- 证书申请时的 DNS 挑战：节点通过 SN 写入 `_acme-challenge` 的 TXT 记录。
- 中继：网关在 NAT 后面时，流量经 SN 分配的中继节点转发（rtcp）。
- 默认域名的 HTTPS：网关还没有向 SN 报告自己的证书时，由 SN 终止默认域名的 TLS。

SN 不是信任根。客户端把 SN 的解析接口当作普通来源：它返回的文档都要按所有者签名验证，它能做的只是让请求失败。例外有两处：

- 通过 SN 注册的名字，SN 是受托控制者：注册时写入的 controller 策略允许 SN 代用户向 BNS 发布这个名字下任意类型的文档，包括所有者文档。BNS 是 `did:bns` 的权威来源，客户端直接采纳 BNS 上的文档。SN 的服务端对所有者文档另有检查，不允许改动已有的身份字段。这些写入都是链上交易，公开可查；名字的所有者（由用户助记词派生的 EVM 地址）可以在链上修改或撤销这份授权。
- 使用 SN 默认域名的 Zone，在网关向 SN 报告自己的证书之前，SN 用自己的通配证书终止这个域名的 HTTPS，能看到请求内容，见[内核：cyfs-gateway](kernel-gateway.md)的“SN 中继”一节。

网关有固定公网 IP 的 Zone 不需要 SN 中继，也不需要地址上报；再用自有域名直接写 A/AAAA 记录，日常访问就不经过 SN。用 `buckyos provision activate` 开通的 `did:web` Zone 完全不依赖 SN 和 BNS。

> **规划：** SN 是过渡设施。长期目标是由 BNS、本地解析器和用户自己控制的网关承担它现在的职责，让 Zone 对 SN 的依赖逐步降到零。

## rtcp：基于设备身份的连接

rtcp 是 cyfs-gateway 实现的隧道协议，作用相当于“以设备 DID 代替证书的 TLS”。发起方先解析对端设备的 DID 文档并验证，得到对端公钥；握手时双方用设备私钥签名，并交换一次性密钥、派生会话密钥，之后的每条数据流都单独加密。握手成功就证明对端持有该设备的私钥，不依赖 CA。每个节点的 rtcp 端口写在设备文档的 `rtcp_port` 里，默认是 2980。

Zone 内节点之间的路由使用 rtcp。调度器生成形如 `rtcp://ood2.<Zone 主机名>/` 的路由，NAT 后的节点经 SN 中继。

Zone 之间的系统服务调用也使用 rtcp。msg-center 和 HomeStation 经本机网关的 SOCKS 入口 `127.0.0.1:3186` 连接对方网关。AICC 使用另一个 Zone 的模型服务时，也通过这个入口登录。对方网关无法验证发起设备时会拒绝连接。直连失败后，客户端退回 HTTPS。退避期满后的下一次请求触发[后台 rtcp 探测](rtcp.md#跨-zone-直连)，业务请求无需等待。经 rtcp 到达的 HTTP 请求会被网关标上对端设备的身份，verify-hub 处理跨 Zone 登录时会用到它，详见[权限与隐私](permission-and-privacy.md)。

协议细节、密钥派生和安全模型见 [rtcp：基于 DID 的 TLS](rtcp.md)。

## 两种访问方式

同一个 Zone 同时支持两种访问方式，分别服务兼容性和强验证：

| | 浏览器（最大兼容） | BuckyOS 节点与客户端（强验证） |
| --- | --- | --- |
| 找到入口 | DNS：`alice.web3.buckyos.ai` 或自有域名 | 解析 `owner`、`zone`、`device` 文档并验签 |
| 确认对端 | CA 签发的 TLS 证书 | rtcp 握手验证设备私钥 |
| 传输 | HTTPS 到 ZoneGateway，或经 SN 中继 | rtcp 隧道，连不通时退回 HTTPS |
| 内容校验 | 依赖 TLS | 另外校验对象 ID（见 [CYFS 协议](cyfs-protocol.md)） |

浏览器路径只要有 DNS 和证书就能用，这是为了让任何设备都能访问 Zone。强验证路径不依赖 DNS 和 CA 的诚实：DNS、SN、HTTPS 网站都可以提供候选材料，但只要拿不到所有者私钥和设备私钥，就无法让客户端接受伪造的文档或连接。

> **规划（部分实现）：** 强验证路径目前用于 Zone 内节点之间和 Zone 之间的系统服务调用。外部客户端（手机、桌面应用、第三方程序）完全不经 CA、直接以 DID 访问 Zone 的通用方式，以及 `cyfs://` 内容链接的端到端验证，还在完善。

## 对应实现

- buckyos-base 仓库 `src/name-lib/`：DID 类型、`DidDocType`，以及 `OwnerDocument`、`ZoneDocument`、`ZoneBootDocument`、`DeviceDocument`、`AgentDocument`、DID Object Card 与 Profile 的定义
- buckyos-base 仓库 `src/name-client/`：解析器 `resolve_did` / `resolve_did_ex`、来源注册、验证与 Zone 托管签名、`BnsProvider`、`WebProvider`、`DnsProvider`、公开资料合并、DID Object 客户端
- buckyos-base 仓库 `src/buckyos-kit/src/machine_config.rs`：`machine.json` 的 `bns_host`、`web3_bridge` 默认值
- `src/kernel/sys_config_service/src/zone_did_resolver.rs`：Zone 的 DID 解析器（`/1.0/identifiers/`、`/.well-known/`）
- `src/kernel/sys_config_service/src/foreign_profile.rs`：去别的 Zone 取用户公开资料及其缓存
- `src/kernel/node_daemon/src/active_server.rs`：激活时的密钥派生、名字映射、向 BNS 发布文档
- `src/kernel/buckyos-api/src/domain_hosting.rs`、`src/kernel/node_daemon/src/domain/`：自有域名的三种配置方式、`_pkx` 归属证明与解析记录
- `src/kernel/node_daemon/src/zone_boot_resolve.rs`：启动时 Zone 文档的解析与本地验签
- `src/kernel/node_active/`：激活页（助记词、EVM 地址、SN 注册、域名配置）
- `src/frame/control_panel/src/user_mgr.rs`：Zone 内用户的 DID 与密钥
- `src/frame/control_panel/src/agent_mgr.rs`、`src/frame/control_panel/src/agent_signing.rs`：Agent 的 DID、文档与代签
- `src/frame/control_panel/src/app_install_resolver.rs`：应用 DID 的 `app` 文档解析
- `src/kernel/buckyos-api/src/app_doc.rs`：`AppDoc`
- `src/kernel/buckyos-api/src/app_schema.rs`：`AgentSpec` 与 Agent 密钥在 system-config 中的路径
- `src/kernel/buckyos-api/src/cross_zone_client.rs`、`src/kernel/buckyos-api/src/cross_zone_auth.rs`：Zone 之间经 rtcp 的调用、退回 HTTPS 与登录断言，按版本取签名者的设备文档（`resolve_signer_key_at`）
- `src/frame/msg_center/src/cyfs_dispatch.rs`：签名消息的验签（当前公钥，再按签名时间取历史版本）
- `src/frame/aicc/src/provider/builtin/zone_aicc.rs`：AICC 以另一个 Zone 的 AICC 为提供方时的跨 Zone 调用
- `src/frame/agent-did-object-lib/`：DID Object 的调用与事件订阅库
- `src/kernel/scheduler/src/zone_route_builder.rs`：Zone 内节点之间的 rtcp 路由
- cyfs-gateway 仓库 `src/apps/bns/`：BNS 合约
- cyfs-gateway 仓库 `src/components/bns-client/`、`bns-evm/`、`bns-indexer/`、`bns-server/`：BNS 客户端（含 SN 的 controller 策略）、EVM 交易、事件索引与读投影、kRPC 和 HTTP 解析服务
- cyfs-gateway 仓库 `src/components/cyfs-sn/`：SN（账号、BNS 代理、DNS 解析、设备在线信息、中继分配）
- cyfs-gateway 仓库 `src/components/cyfs-gateway-lib/src/rtcp/`：rtcp
- buckyos-websdk 仓库 `cli/modules/provision.ts`：不经 SN 和 BNS 的本机开通
- buckyos-websdk 仓库 `cli/modules/obj.ts`：`buckyos obj` 命令

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [认识 BNS](<../../design/arch/认识BNS.md>)
- [BNS 去中心的名字系统](<../../design/arch/BNS 去中心的名字系统.md>)
- [Zone DID 与 hostname 用语统一](<../../design/arch/zone_did和host_name用语统一.md>)
- [Booting 阶段 resolve DID Document 的特殊处理](<../../design/arch/BuckyOS Booting阶段 resolve-did-document的特殊处理说明.md>)
