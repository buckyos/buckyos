# 内核流程：启动引导

单机操作系统开机时，需要的东西都在本机磁盘上。由多台设备组成的系统不一样：节点开机时只知道自己，要加入 Zone，还得知道这个 Zone 属于谁、有哪些核心节点、它们现在在哪里，并且能确认这些信息没有被篡改。本文讲 BuckyOS 的节点从开机到连上 Zone 的全过程：激活时建立了什么，每次启动从哪里取得缺少的信息、怎么验证，核心节点之间怎样互相找到，普通节点怎样加入。读者是想了解 BuckyOS 内核的贡献者和第三方开发者；读完应能说清楚节点启动的每一步依赖哪个文件、哪项外部服务，出了问题会卡在哪里。

## 为什么启动需要外部信息

先说几个名词。Zone 是一个用户拥有的一组设备，是 BuckyOS 管理和调度的基本范围。Zone 里的设备叫节点；其中承载 system-config（Zone 的 KV 真相源）、调度器等核心服务的节点叫 OOD（Owner Online Device）。现在一个 Zone 有 1 个 OOD，由 2n+1 个 OOD 组成的高可用 Zone 是规划（见后文“OOD 之间如何互相找到”）。SN（Super Node）是公网上的协助节点，为 Zone 提供域名解析、证书挑战和中继。DID 是去中心化身份标识，解析 DID 得到的文档叫 DID 文档，里面有公钥和启动所需的信息。

BuckyOS 主要运行在家庭和小团队的网络里。启动设计建立在下面几个假设上：

- 设备通常在 NAT 后面，IP 会变，可能没有公网入口；
- DNS 可能被污染，网络上拿到的任何信息都要能独立验证；
- 设备一般没有键盘和显示器，用户只能远程管理。一次错误的配置如果让系统再也连不上，用户可能就只能把设备抱回来重装。

由此得出启动引导的分工：**激活建立信任，启动恢复信任，运行期演进状态。** 激活时，所有者（Zone 的拥有者）把设备纳入自己的 Zone，信任根（所有者的公钥）就此写到本机；之后每次启动只用这份本地信任根去验证从网络上拿到的信息，不在启动时更换信任根；Zone 的拓扑变化要么在运行期完成，要么在下一次启动时以“能平滑过渡”为前提被接受。

## 节点开机时知道什么

下表列出启动需要的信息、来源，以及怎样确认可信。路径里的 `etc/`、`security/`、`local/` 都相对于运行时目录 `$BUCKYOS_ROOT`（默认 `/opt/buckyos/`）。

| 需要的信息 | 来源 | 怎样确认可信 |
| --- | --- | --- |
| 我属于哪个 Zone、所有者是谁、所有者公钥 | `etc/node_identity.json`（激活时写入） | 本身就是信任根，激活时由所有者确认 |
| 本机的设备私钥、设备文档 | `security/<设备主机名>/`、`local/identity/<设备主机名>/` | 设备文档由所有者签名 |
| Zone 文档：OOD 列表、SN、入口节点 | 上一次接受的状态（Last Known Good State）、`resolve_did` 解析、DNS TXT 记录 | 只接受所有者签名的 JWT，用本机的所有者公钥验签 |
| 中继用哪台 SN | `etc/sn_zone_info.json`，没有时用 Zone 文档里的 `sn` | 来自激活时 SN 账号的应答；SN 只转发加密流量 |
| 其它 OOD 现在的地址 | 局域网 UDP 发现、`finder_cache.json`、DNS、SN | 发现应答携带所有者签名的设备文档 |
| 用户、服务、权限等其它一切 | system-config | 启动后由 system-config 提供 |

“设备主机名”是设备 DID 的主机名形式，例如 `ood1.test.buckyos.io`。这张表也是排查启动问题的地图：前两行缺失，节点会进入激活模式；第三行拿不到，首次启动会失败；第四、五行拿不到，多节点之间连不上，但单 OOD 的 Zone 仍能在本机启动。

## 激活：第一次建立信任

### 激活服务

新装的节点由系统服务以 `node_daemon --enable_active` 启动（Linux 上是 systemd 单元 `buckyos.service`）。node-daemon 是每个节点上负责把节点拉到目标状态的进程。它启动后先读 `etc/node_identity.json`；读不到或格式不对，就说明这台设备还没激活，于是在 3182 端口启动激活服务：

- `POST /kapi/active`：激活用的 kRPC 接口；
- `GET /device`：返回设备的简要信息（主机名、架构、操作系统、CPU、内存、磁盘和激活状态），用来在激活前展示是哪台设备；
- `/`：激活页（源码在 `src/kernel/node_active/`），静态文件安装在 `bin/node-active/`，同目录的 `active_config.json` 配置所用的 SN（`sn_base_host`、`http_schema`，可选的 `acme_issuer`）。

> **规划：** 局域网内用 UDP 广播自动找到待激活设备，以及用设备标签上的密钥保护 `/device` 接口，目前没有实现。现在要用设备的 IP 打开 `http://<设备 IP>:3182/`。

怎样打开激活页、每一步填什么，见[企业部署指南](../../sdk/zh_CN/enterprise/deploy.md)的“激活”一节。下面只讲激活页的选择对启动有什么影响。

### 接入方式与域名

激活页的第一步是选择接入方式，它决定外部流量怎样进到 Zone，对应设备文档里的 `net_id`：

| `net_id` | 激活页上的选项 | 入口节点的可达性 | 经 SN 中继的流量 |
| --- | --- | --- | --- |
| `nat` | SN 中转 | 没有公网入口 | 全部 |
| `portmap` | 直连，只映射 RTCP 端口 | 能映射 rtcp 端口（默认 2980），不能映射 443 | HTTP(S)；rtcp 直连 |
| `wan_dyn` | 直连，完整端口映射 | 443 和 2980 公网可达，IP 会变 | 平时不用，保留一条到 SN 的后备隧道 |
| `wan` | 固定公网 IP | 443 和 2980 公网可达，IP 固定 | 不用，也不连 SN |

rtcp 是 BuckyOS 用设备 DID 认证的加密隧道协议，见[rtcp：基于 DID 的 TLS](rtcp.md)。

域名有两类：

- 默认域名 `<用户名>.web3.<SN 域名>`。Zone 的 DID 就是所有者在 BNS（BuckyOS 的去中心名字系统）上的 DID，形如 `did:bns:<用户名>`。地址和引导记录都由 SN 应答，证书由节点通过 SN 完成 DNS-01 挑战自动签发。
- 自有域名，Zone 的 DID 是 `did:web:<域名>`。DNS 可以交给 SN 托管、手工管理，或者给节点一个 DNS 服务商的 token 由它代写记录；证书可以自动签发，也可以上传。三种方式都要一条 `_pkx.<域名>` TXT 记录证明域名属于这个所有者。激活前节点直接向权威 DNS 检测记录，全部通过才允许激活，提交时再检测一次。各家服务商的 token 怎样申请见 [DNS 服务商接入](../../sdk/zh_CN/enterprise/dns-providers/README.md)，上传证书的要求见[自备证书](../../sdk/zh_CN/enterprise/custom-cert.md)。

自有域名的托管信息叫 `DomainHosting`，激活时写进启动配置，首次启动后保存在 system-config 的 `system/domain_hosting`。默认域名没有这一项。

激活和运行时域名检查用公共 DNS over HTTPS（DoH）查找父域及其权威服务器。节点优先使用 `dns.alidns.com`，请求失败后尝试 `dns.google` 和 `cloudflare-dns.com`。权威记录检查仍直接向对应的权威服务器查询。

### 激活的提交

激活页与激活服务之间的交互是：

1. `prepare_active_documents`：服务端根据所有者文档、名字和接入方式，生成 Zone 引导文档、设备文档和设备迷你文档。激活页建立的 Zone 只有一个 OOD，名字固定为 `ood1`。
2. 所有者用自己的私钥签名这些文档（在钱包里签，或用助记词经 `sign_web_active_documents` 签），再由 `assemble_zone_document` 组装出带签名的 Zone 文档。
3. `commit_active`：服务端再次校验全部文档；自有域名时再次检测 DNS；通过 SN 把 Zone 文档、设备文档（以及需要更新时的所有者文档）发布到 BNS，并等到能从 BNS 读回相同内容；向 SN 登记设备在线，取回 SN 分配的中继等 Zone 信息；SN 托管且自动签发证书时，确认 SN 的证书挑战可用。全部成功后才写本机文件。
4. 写完文件约 2 秒后，node-daemon 退出，由系统服务重新拉起，这次它能读到 `node_identity.json`，进入正常启动。激活页在提交后等 2 分钟，然后每 5 秒探测一次 Zone 是否可以访问，最多等到第 5 分钟。

激活写下的文件：

| 文件 | 内容 |
| --- | --- |
| `security/<设备主机名>/authentication.private.pem` | 设备的 Ed25519 私钥 |
| `local/identity/<设备主机名>/did.json`、`device_doc.jwt`、`device_mini_doc.jwt` | 设备文档（JSON 与所有者签名的 JWT）和迷你文档 |
| `security/start_config.json` | 启动配置：所有者文档、各文档的 JWT、管理员密码哈希、访客设置、启用的功能，自有域名时还有 `domain_hosting`。首次启动生成 system-config 内容时使用 |
| `etc/zone_document.jwt` | 所有者签名的 Zone 文档 |
| `etc/<Zone 主机名>.zone_lkgs.json` | 激活时签出的 Zone 文档，作为 Last Known Good State（见下文） |
| `etc/sn_zone_info.json` | SN 返回的 Zone 信息，其中 `relay_sn` 是实际承担中继的 SN |
| `etc/node_gateway_params.json` | 本机网关参数：设备 DID 和 rtcp 端口 |
| `etc/host_account.json` | 所有者为 Agent 指定的本机账号（只在指定了账号时） |
| `etc/node_identity.json` | Zone DID、所有者 DID、所有者公钥、设备名、设备 DID |

使用自有域名时，DNS 服务商的 token 存在 `security/dns_credentials/`，上传的证书存在 `local/identity/` 和 `security/` 下以域名命名的目录里。node-daemon 以 `node_identity.json` 是否存在判断设备是否已激活，所以它在身份文件里最后写入。

有固定公网 IP 和自有域名时，也可以在设备上运行 `buckyos provision activate` 离线激活。它在本机生成所有者和设备的密钥与文档，将签名的 Zone 文档写入 `etc/zone_document.jwt`，并把本地启动所用的引导配置写入 `etc/<域名>.zone.json`。`buckyos provision status --root <运行时目录>` 检查这些材料。管理员配置地址记录后，可由 cyfs-gateway 通过 DNS-01 签发并续期证书。操作步骤见[企业部署指南](../../sdk/zh_CN/enterprise/deploy.md#不使用-sn-的离线激活)。

## 启动：恢复信任

### 启动顺序

激活之后，node-daemon 每次启动按下面的顺序工作（`src/kernel/node_daemon/src/node_daemon.rs` 的 `async_main`）：

```mermaid
sequenceDiagram
    participant ND as node-daemon
    participant Net as BNS / DNS / SN
    participant GW as cyfs-gateway
    participant SC as system-config
    participant SCH as scheduler --boot
    ND->>ND: 读 node_identity.json，把所有者公钥设为本地信任根
    ND->>ND: 读本机设备文档和私钥
    ND->>Net: 解析并验证 Zone 文档（或直接使用上次接受的版本）
    ND->>ND: 按 Zone 文档确定本机角色
    ND->>GW: 写启动期网关配置，启动 cyfs-gateway
    alt 本机是 OOD
        ND->>SC: 启动 system-config（3200），登记本机设备
        ND->>SC: 读 boot/config
        opt 不存在且本机是第一个 OOD
            ND->>SCH: 运行 scheduler --boot
            SCH->>SC: 写入初始配置，刷新信任密钥
        end
    else 普通节点或独立的 ZoneGateway
        ND->>GW: 经本机 3180 转发到 OOD 上的 system-config 登录
    end
    ND->>ND: 进入主循环，按 system-config 收敛本机状态
```

逐步说明：

1. 读取 `etc/node_identity.json`。读不到时，带 `--enable_active` 就进入激活模式，否则报错退出。
2. 把所有者公钥合成为一份最小的所有者文档，锁定在本进程的名字解析器里。此后对所有者文档的解析都在本地完成，不在线解析。
3. 读本机设备文档和设备私钥，写 `etc/node_gateway_params.json`。
4. 取得并接受 Zone 文档（下一节）。
5. 根据 Zone 文档的 OOD 列表确定本机角色：OOD、ZoneGateway（对外入口但不是 OOD）或普通节点。
6. 多 OOD 的 Zone 里，OOD 启动局域网发现服务；需要时在局域网里寻找其它 OOD（见“OOD 之间如何互相找到”）。
7. 生成启动期的网关配置并启动 cyfs-gateway（节点上的网关进程，见[内核：cyfs-gateway](kernel-gateway.md)）。这样在调度器还没产出正式配置之前，本机的 `127.0.0.1:3180/kapi/system_config` 就能被转发到 OOD。
8. 设置环境变量 `BUCKYOS_ZONE_DOC`（Zone 文档的 JSON）和 `BUCKYOS_THIS_DEVICE`（本机设备文档的 JSON），用设备私钥签发启动期使用的令牌。
9. OOD 启动本机的 system-config 并等待它就绪（最多 60 秒），然后读取 `boot/config`；普通节点通过本机网关登录 OOD 上的 system-config，失败时每 5 秒重试。
10. 停止局域网发现服务，把本机 `http://127.0.0.1:3180` 登记为本 Zone 名字解析的快速通道，进入主循环。

### 取得 Zone 文档

Zone 文档描述 Zone 的拓扑：有哪些 OOD、各自承担什么角色、用哪台 SN、谁是对外入口。它不能当作普通的 DID 解析处理：解析别人的 DID 文档时，对方系统已经在运行；解析自己的 Zone 文档，却是为了把自己的系统跑起来，这时 Zone 自己的解析服务往往还不存在。所以这一步分两层：解析层找到并验证候选文档，启动状态机决定是否接受（`src/kernel/node_daemon/src/zone_boot_resolve.rs` 的 `boot_resolve_zone_document`）。

依次检查以下来源：

1. 调试覆盖文件 `etc/<Zone 主机名>.zone.json`。存在时直接使用，不做网络发现，也不参与后面的状态演进。`buckyos provision activate` 和开发环境的配置都使用它。
2. Last Known Good State（简称 LKGS），即 `etc/<Zone 主机名>.zone_lkgs.json`，保存上一次被接受的 Zone 文档。没有它是首次启动（First Boot），有它是正常重启（Warm Restart）。经激活页激活的节点在激活时就写好了 LKGS，所以第一次开机也按正常重启处理。
3. 网络发现，按顺序取第一个成功的结果，每一步最多 10 秒：
   - `resolve_did` 解析管线：`did:bns` 查 BNS，`did:web` 查 `https://<域名>/.well-known/`，以及本机的 DID 缓存；
   - 直接查询 DNS TXT 中的引导记录，用本机的所有者公钥验签后转换成 Zone 文档。这一步不依赖 Zone 自己的 HTTPS 服务。

激活时就写 LKGS，是因为首次启动时 Zone 还没起来，向自己的域名发 HTTPS 请求可能一直等到超时（例如路由器不支持回环访问自己的公网 IP），而激活刚签出、并从 BNS 读回确认过的文档不需要再发现一遍。

网络上的候选无论来自哪里，都要通过同样的校验：必须是 JWT 且能用 `node_identity.json` 里的所有者公钥验签（不带签名的 JSON 一律拒绝）；`id` 必须是本 Zone 的 DID；所有者必须一致；文档声明的密钥必须就是本机保存的所有者公钥。本机文件（调试覆盖文件、LKGS）与 `node_identity.json` 同级信任，允许是 JSON，但同样要通过后两项检查，防止重新激活到另一个 Zone 后读到旧状态。启动的信任锚是激活时建立的所有者公钥，而不是 HTTPS 证书。

### 接受规则

拿到候选文档后，状态机按启动类型处理：

| 情况 | 首次启动 | 正常重启 |
| --- | --- | --- |
| 解析失败、签名不对、DID 不匹配 | 启动失败 | 忽略，用 LKGS 继续启动 |
| 与 LKGS 相同 | — | 使用 |
| 签发时间（`iat`）比 LKGS 旧 | — | 当作回滚，忽略 |
| `iat` 相同但内容不同 | — | 当作版本冲突，忽略 |
| 新文档里没有 OOD | — | 忽略 |
| 在 1 个 OOD 与多个 OOD 之间变化 | — | 忽略：单机模式与共识集群的切换不能在启动时自动完成 |
| 本节点的角色变了（OOD、ZoneGateway、普通节点互转） | — | 忽略：可能让系统失去管理入口 |
| 其它变化（例如 3 个 OOD 变 5 个） | — | 接受，写入 LKGS |
| 首次启动解析成功 | 接受，写入 LKGS | — |

被忽略时，日志里写明候选文档和 LKGS 的 `iat` 以及忽略原因。原则是：上一次成功运行的状态比任何新拿到的状态都更可信，新文档必须能从当前状态平滑过渡过来才被接受。目的不是保守，而是保证远程系统在任何一次配置更新之后仍然可以管理。

本机是 Zone 里唯一的 OOD 时，启动不依赖其它设备，等待网络解析只会让断网时的启动变慢。这种节点直接用 LKGS 启动，解析放到后台：启动后立即解析一次，之后每小时一次，失败时按 30 秒到 10 分钟退避。后台解析绕开本机的 Zone 解析器和解析缓存（里面是启动时放进去的文档）；接受的结果写进 LKGS，下一次启动才生效，并记一条警告日志，写明 `iat`、OOD 列表和 SN 的变化。其它角色和多 OOD 的节点要靠当前的 OOD 列表才能进入 Zone，仍然先解析再启动。

所有者公钥是整个 Zone 的信任根，内部权限、签名验证都依赖它。如果启动时在线解析所有者文档，一旦它被误改或被替换，整个系统可能无法管理，所以启动阶段只使用 `node_identity.json` 里的所有者公钥。

> **规划：** 更换所有者密钥需要一个受控的维护流程：停止 Zone、进入维护模式、替换各节点 `node_identity.json` 里的所有者信息、验证后重新启动。目前没有提供这样的命令。

### DNS 里的引导记录

DNS TXT 记录有长度限制，Zone 在 DNS 里的引导信息分成三条：

- `BOOT=`：Zone 引导文档（所有者签名的 JWT），包含 OOD 列表、SN 和有效期；
- `PKX=`：所有者公钥的 x 分量，解析器用它对 `BOOT` 做自验证；
- `DEV=`：入口节点的设备迷你文档（所有者签名的 JWT），带 rtcp 端口等启动阶段需要的字段。

这三条由 SN 按 BNS 上的文档应答，用户不需要自己写；手工或 DNS API 管理的自有域名没有这三条记录，首次启动依靠激活时写下的 LKGS。注意它们和证明域名归属的 `_pkx.<域名>` 是两回事。

Zone 引导文档里的 OOD 列表用一种紧凑的描述串，文法是 `[#|$]<名字>[:<IP>][@<net_id>]`：

| 前缀 | 含义 |
| --- | --- |
| 无 | 既是 OOD，也可以承担对外入口 |
| `#` | 只做对外入口（ZoneGateway），不是 OOD |
| `$` | 只做 OOD，不承担对外入口 |

带 IP 而没写 `net_id` 时视为 `wan`。例如 `["$ood1", "#gate1:203.0.113.7"]` 表示内网的 `ood1` 只承担 OOD 职责，公网上的 `gate1` 只做入口：一台廉价的云主机就能做 ZoneGateway，从而不依赖 SN 中继。列表里第一个可以承担入口的条目是默认的 ZoneGateway。

## 第一次启动：生成 `boot/config`

OOD 启动 system-config（端口 3200）后，先把本机的设备文档和设备信息登记进去，然后读取 `boot/config`。这个键不存在，说明 Zone 从未初始化过，进入 BOOT_INIT 流程：

1. 只有 OOD 列表里的第一个 OOD 执行初始化；其它 OOD 每 5 秒检查一次，等它完成。多 OOD 时，第一个 OOD 还要等所有 OOD 都登记了设备信息。
2. node-daemon 运行 `scheduler --boot`（`src/kernel/scheduler/src/main.rs`）。调度器从 `BUCKYOS_ZONE_DOC` 读取 Zone 文档；如果 `boot/config` 已经存在，它拒绝执行，避免覆盖已经初始化的 Zone。
3. 调度器用 `security/start_config.json` 渲染初始化模板（优先 `security/scheduler/boot.template.toml`，没有时用 `etc/scheduler/boot.template.toml`），再补上 Zone 配置、verify-hub 密钥、核心服务的定义、默认用户、OOD 的节点配置，逐项写入 system-config。写入用的是“创建”，已经存在的键会让初始化失败。其中 `boot/config` 保存 `ZoneConfig`：一份公开的 Zone 文档加上 verify-hub 公钥等内部字段。
4. 调度器执行一轮调度，然后让 system-config 刷新信任密钥：把所有者公钥和 verify-hub 公钥加入信任列表。verify-hub 是统一登录、签发会话令牌的服务，此后各服务用它签发的令牌访问 system-config。

初始化失败时 node-daemon 等 5 秒重试。初始化成功后，node-daemon 读出 `boot/config`，设置环境变量 `BUCKYOS_ZONE_CONFIG`，进入正常运行。

verify-hub 运行之前没有人能拿到会话令牌，所以 system-config 在没有 `boot/config` 时处于引导模式：只接受本机 node-daemon 用设备私钥签发的引导断言，只允许初始化需要的操作；信任密钥刷新后这个模式永久关闭。细节见[内核：system-config](kernel-system-config.md)的“引导模式”。

由此可知，`boot/config` 不只是 Zone 信息，还是 system-config 信任列表的来源。它缺失或损坏时，后果往往表现为大量看似无关的权限错误。

## OOD 之间如何互相找到

多 OOD 的 Zone 里，OOD 启动时要和其它 OOD 建立 rtcp 隧道。难点是：知道对方的名字，却不知道它现在的 IP。地址的来源有：

- 局域网发现：多 OOD 时，OOD 在 UDP 2980 端口运行发现服务（与 rtcp 的 TCP 2980 端口号相同，协议不同）。寻找方在每块网卡的 IPv4 广播地址上每 2 秒广播一次请求，最多等 3 秒。请求和应答都带签名的身份；应答里有对方由所有者签名的设备文档，寻找方用所有者公钥验证，并确认属于同一个所有者。结果写进本机的 `local/node_daemon/finder_cache.json`，有效期 7 天；广播失败时使用缓存。OOD 启动完成后停止发现服务。
- Zone 文档里 OOD 描述串携带的 IP，以及设备文档里由所有者签名的 IP。
- DNS 和 SN 的查询结果。
- 启动完成后，system-config 里各节点上报的设备信息（`devices/<节点名>/info`）。

node-daemon 据此为本机生成启动期的路由表 `etc/node_gateway_info.json`：到每个其它 OOD 有一条直连候选 `rtcp://<OOD 名>.<Zone 主机名>/`；Zone 有 SN、且本机和目标都不是 `wan` 时，再加一条经 SN 中继的备用候选。中继候选里，rtcp 隧道仍然以目标设备的身份端到端建立，SN 只转运加密后的数据。到 system-config 的服务选择指向所有 OOD 的 3200 端口。需要长期保持的隧道目标写进 `etc/node_gateway.json`：其它 OOD、非 OOD 的入口节点，以及本机不是 `wan` 时的 SN 中继。

网关只在这份路由表给出的候选里选择，不会自己发明中继路径；候选的格式和选择规则见[内核：cyfs-gateway](kernel-gateway.md)的“服务选择”。启动完成后，调度器根据各节点上报的网络观测为每个节点重新生成路由表，覆盖启动期的版本。

> **规划（部分实现）：** 2n+1 个 OOD 的 Zone 还不能完整运行。已经实现的是：角色识别、局域网发现、OOD 之间的长期隧道和中继候选、由第一个 OOD 统一初始化。尚未实现的是：system-config 目前是单机存储，没有在 OOD 之间复制数据，每个 OOD 读写的是自己本机的 system-config；也还没有“与至少 n 个其它 OOD 建立隧道后才进入 system-config 启动”的约束。

## SN 在启动中的作用

SN 在启动阶段做三件事：

- 应答引导记录：默认域名和 SN 托管的域名，由 SN 按 BNS 上的文档应答 `BOOT`、`PKX`、`DEV` 记录和地址记录。
- 中继：本机不是 `wan` 时，cyfs-gateway 与 SN 保持一条 rtcp 隧道，Zone 外的请求经这条隧道进来。目标优先用 `etc/sn_zone_info.json` 里的 `relay_sn`，为空时用 Zone 文档里的 `sn`。进入运行后，node-daemon 每小时向 SN 刷新一次这份信息，失败时按 15 秒到 5 分钟退避；`relay_sn` 变化时重启 cyfs-gateway 以更新隧道。
- 在线登记：节点向 SN 上报在线状态和地址，SN 据此应答动态地址。

“流量是否经 SN 中继”“SN 是否应答地址”“SN 是否应答证书挑战”是三件独立的事：第一件只看接入方式，后两件看域名由谁解析。所以 `wan` 也可以用 SN 托管的域名，SN 应答固定 IP 和证书挑战，但不中继流量。完全不用 SN 的只有“`wan` + 自有域名 + `buckyos provision activate`”这一种组合。

## 普通节点如何加入

不在 OOD 列表里的设备是普通节点；带 `#` 前缀、不是 OOD 的入口节点也走同一条路径。它们启动时 Zone 通常已经在运行，目标只有一个：连上 system-config。

1. 和 OOD 一样，先取得并接受 Zone 文档。
2. 在局域网里寻找 OOD。这样即使对外入口失效，局域网内仍然可以访问。
3. 生成启动期路由表，把 system-config 指向各 OOD。普通节点与至多 2 个 OOD 保持长期隧道，独立的入口节点与 OOD 列表里的其它所有节点保持；本机不是 `wan` 时再加一条到 SN 中继的隧道。
4. 启动 cyfs-gateway，然后通过本机 `http://127.0.0.1:3180/kapi/system_config` 登录。网关把请求经 rtcp 转发到 OOD。网关还没就绪或 OOD 还没启动时，每 5 秒重试。
5. 登录成功后取得 `ZoneConfig`，进入主循环，之后由调度器下发正式的网关配置。

> **规划：** 把一台新设备作为普通节点加入已有 Zone 的用户流程还没有实现：激活页和 `buckyos provision activate` 都只创建 OOD（`ood1`）。普通节点需要的身份文件目前只能由开发工具生成。

## 常见问题

- 首次启动卡在“boot resolve zone document failed”：没有 LKGS，又从网络上拿不到可验证的 Zone 文档。检查 `etc/` 下是否有 `<Zone 主机名>.zone_lkgs.json`，以及 BNS、DNS 是否可达。
- 日志里出现“NOT smoothly evolvable”：解析到的新 Zone 文档被状态机拒绝，系统按 LKGS 启动。这是预期行为，日志写明了原因。
- `scheduler --boot` 报 `boot/config already exists`：Zone 已经初始化过，或 system-config 里恢复了旧数据，需要先弄清楚它为什么存在，而不是删除它。
- 启动后大量 `NoPermission`：先检查 `boot/config` 是否完整，信任列表由它生成。

## 对应实现

- `src/kernel/node_daemon/src/node_daemon.rs`：启动顺序（`async_main`）、system-config 的启动与 `boot/config` 初始化、普通节点登录、主循环中的网关配置同步与 SN 信息刷新
- `src/kernel/node_daemon/src/zone_boot_resolve.rs`：Zone 文档的发现、校验、接受规则，LKGS 读写，本地所有者信任的安装，后台刷新
- `src/kernel/node_daemon/src/boot.rs`：角色识别、局域网寻找 OOD、启动期路由表和长期隧道目标
- `src/kernel/node_daemon/src/finder.rs`：局域网 UDP 发现与 `finder_cache.json`
- `src/kernel/node_daemon/src/sn_zone_info.rs`：`sn_zone_info.json` 与 SN 中继的选择
- `src/kernel/node_daemon/src/active_server.rs`：激活服务（3182 端口）、激活文档的准备与提交、激活文件的写入
- `src/kernel/node_daemon/src/domain/`：自有域名的记录计划、检测、DNS API 写入、证书与运行期检查
- `src/kernel/node_daemon/src/main.rs`：`--enable_active` 等启动参数
- `src/kernel/node_active/`：激活页（`src/startup.ts` 是提交后的启动探测）
- `src/kernel/buckyos-api/src/device_identity.rs`：身份文件的路径与写入、启动配置的 schema
- `src/kernel/buckyos-api/src/domain_hosting.rs`：`DomainHosting` 与 `system/domain_hosting`
- `src/kernel/scheduler/src/main.rs`：`scheduler --boot`
- `src/kernel/scheduler/src/system_config_builder.rs`：初始化写入的 system-config 内容
- `src/kernel/sys_config_service/src/main.rs`：引导模式与信任密钥刷新
- `src/rootfs/etc/scheduler/boot.template.toml`：初始化模板
- websdk 仓库的 `cli/modules/provision.ts`、`src/provision_activate.ts`：`buckyos provision` 命令行激活
- `src/active.ts`：仓库内的命令行激活脚本，与 `buckyos provision activate` 做同样的事
- buckyos-base 仓库的 `src/name-lib/src/zone.rs`：Zone 引导文档、OOD 描述串
- buckyos-base 仓库的 `src/name-client/`：DID 解析管线与 DNS TXT 引导记录的解析（`src/provider.rs`）

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [Booting 阶段 resolve-did-document 的特殊处理说明](<../../design/arch/BuckyOS Booting阶段 resolve-did-document的特殊处理说明.md>)
- [Zone Boot Config 与 ZoneGateway](<../../design/arch/gateway/zone-boot-config与zone-gateway.md>)
- [Boot Gateway 配置生成逻辑](<../../design/arch/gateway/boot_gateway的配置生成.md>)
- [设备激活协议](../../design/设备激活协议.md)
- [第三章：启动自己的 Zone](<../../design/sdk/introduce/Chapter3 Start zone.md>)
