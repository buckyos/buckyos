# 内核：cyfs-gateway

BuckyOS 的每个节点上都运行着一个 cyfs-gateway 进程。Zone 内服务之间的调用、浏览器从外网访问 Zone、跨 NAT 的设备互联、TLS 证书的申请与续期，都经过它。本文讲 cyfs-gateway 在 BuckyOS 里承担的三个角色（NodeGateway、ZoneGateway、SN 中继），它的核心机制（tunnel 框架、process chain 配置语言），一个请求怎样被选到某个节点上的某个服务实例，以及它的配置从哪里来。读者是要理解 BuckyOS 网络结构的贡献者和第三方开发者；读完应能看懂节点上的网关配置文件，并知道一个请求“为什么走了这条路”该从哪里查起。

cyfs-gateway 是一个单独的仓库（<https://github.com/buckyos/cyfs-gateway>）。下文引用它的源码时写作“cyfs-gateway 的 `src/…`”；不带仓库名的路径都在 BuckyOS 仓库里。

## 为什么需要一个内核级网关

BuckyOS 的节点多在家庭网络里：没有固定公网 IP，经常在 NAT 后面，设备的局域网地址随路由器重启而变化，一个 Zone 的设备还可能分布在几个不同的局域网。如果让每个服务自己处理这些问题，每个服务都要实现地址发现、穿透、中继、加密和身份校验。

BuckyOS 把这些问题集中交给 cyfs-gateway：

- 服务只监听本机端口，大多只绑定 `127.0.0.1`，不直接暴露到网络上；
- 访问其它节点上的服务时，调用方只访问本机网关，由网关决定是直连、经 rtcp 隧道还是经中继；
- 设备之间的连接用 rtcp（基于设备 DID 认证的加密隧道，见[rtcp：基于 DID 的 TLS](rtcp.md)），所以服务协议本身可以是明文 HTTP，传输仍然加密，并且知道对端是哪台设备；
- 对外入口的 TLS 终止、按子域名路由、证书申请都在网关上完成。

网关的转发规则不写死在代码里，而是由调度器生成的数据文件驱动。调度器出问题时，网关继续按最后一份已落地的配置工作。

## 三个角色

同一个 cyfs-gateway 程序，因配置不同承担不同的角色。

### NodeGateway：每个节点的统一入口

每个节点上的 cyfs-gateway 都是这个节点的 NodeGateway。它在 3180 端口提供 HTTP 服务，本机的系统服务和应用都通过 `http://127.0.0.1:3180/kapi/<服务名>` 访问 Zone 内任意节点上的服务；容器里的应用访问的是宿主机在容器网络上的地址加 3180 端口。kRPC（系统服务之间的 RPC 协议）的服务通常就挂在 `/kapi/<服务名>` 下。

运行时库选择服务地址的规则（`src/kernel/buckyos-api/src/runtime.rs` 的 `get_kernel_service_url`、`get_zone_service_url`）：

- 运行在节点上的服务和应用后端：目标服务在本节点上有正在运行的实例时，直接访问它的实际端口；否则访问本机 NodeGateway 的 3180 端口。即使目标在同一局域网、可以直连，也经过网关走 rtcp，因为局域网里的明文流量同样不安全。
- 运行在 Zone 外的客户端：访问 `https://<Zone 主机名>/kapi/<服务名>`，即从 ZoneGateway 进入。

3180 端口实际绑定在所有地址上（`[::]:3180`），因为容器里的进程也要访问它。所以 3180 的安全不能依赖绑定地址，而是由主机防火墙、网关的路由规则和服务自身的鉴权共同承担。

`node_gateway` 这个 HTTP 服务（同时支持 HTTP/1.1 和 HTTP/2，上游响应超时 900 秒）按下面的规则把请求分派出去，规则写在 `src/rootfs/etc/boot_gateway.yaml` 里：

| 请求 | 交给谁 |
| --- | --- |
| 路径 `/kapi/<服务名>` | 该服务 |
| `/.well-known/*`、`/1.0/identifiers/*` | system-config（Zone 自己的 DID 文档由它提供） |
| `/sso_callback`、`/sso_refresh`、`/sso_logout`、`/sso/oauth/*` 等 | control-panel（登录流程） |
| `/ndm/*`、`/ndn/*`、`/nfs/v1/*`、`/bucket/*`、`/s3/*`、`/kapi/dfs/*` | nfs-server |
| `/home/*` | homestation |
| `/kapi/kevent/*` | 本机的 kevent 服务（3181 端口） |
| 主机名 `public.<Zone 主机名>` | 本机的公开目录 |
| 主机名 `<应用>.<Zone 主机名>` 或 `<应用>-<Zone 主机名>`，或 Zone 主机名本身 | 对应的应用或系统页面 |

`/kapi/kevent/*` 在其它所有检查之前就转发给本机的 kevent，kevent 的 HTTP 入口也不要求会话令牌（见[内核流程：kevent 与 kmsg](flow-kevent-kmsg.md)）。对应用页面，网关先做登录检查：公开应用直接放行；其它应用要求 Cookie 里的 `buckyos_session_token` 由 verify-hub 签发、是用户会话、目标正是这个应用实例，否则重定向到 `https://sys.<Zone 主机名>/login`。转发前，网关删除客户端自带的 `X-Cyfs-Rtcp-Device`、`X-Cyfs-Rtcp-Trust` 等头，再按 rtcp 握手的结果重新填写，服务因此可以相信这个头里的设备身份；同时写入 `X-Forwarded-Proto` 和 `X-Forwarded-Host`。服务路径的权限判断在服务内完成，见[权限与隐私](permission-and-privacy.md)。

对于允许访客访问且有 `dir_pkg_id` 的静态网页应用，`node_gateway` 通过 `public_static_app` 调用应用的目录服务。这个 HTTP 服务根据 `Accept-Encoding` 对至少 256 字节的 HTML、CSS 和 JavaScript 响应启用 Brotli 或 gzip。私有应用、动态应用、登录和 API 请求沿用原有转发路径。

静态网页应用升级时，浏览器可能已经拿到旧首页，还没请求它引用的脚本。node-daemon 按应用实例和访问模式生成当前目录服务（`static_server`），把它指向该版本 Web 包的对象目录。每个在用的包还按对象 ID 注册一个目录服务。这样即使网关已读到新的路由表、尚未重载目录服务，旧脚本也仍能找到。重载后，新导航从新目录取首页，包括复用同一条 HTTP/2 连接的请求。

调度器在同一轮里写入路由表和各应用的目录服务。node-daemon 逐个安装 Web 包，重载后按应用上报结果。某个包安装失败只影响它自己：该应用记录失败原因，访问范围没变时网关继续提供它的上一版，其他应用照常切换。节点在后续主循环里重试。

node-daemon 在同一份目录服务配置中写入实际包目录和包对象 ID（`etag_namespace`）。目录服务用该标识、目录内的实际文件路径和文件大小生成弱 ETag，原文、gzip 和 Brotli 共用这个标签。可复现构建常把文件时间归零，因此包目录省略 `Last-Modified`，也不接受仅按日期命中的条件请求。包目录必须保持只读，更新文件要发布新包并切换标识。重启和回滚到同一包时，原标签仍有效。

固定网址默认返回 `Cache-Control: no-cache`。浏览器可以保留正文，下次 GET 或 HEAD 带上 `If-None-Match`，匹配时网关返回 304 和原缓存策略。私有应用每次先鉴权，使用 `private, no-cache`。只有公开应用开启 `immutable_assets`，对符合[静态应用文件命名约定](../../sdk/zh_CN/app-static-web.md)的资源核对内容摘要，匹配时允许缓存一年。校验结果只在当前目录服务实例中复用。

只有主机入口、实例、公开或私有模式和包名都没变时，节点才为上一个版本生成 `previous_static` 清单。清单只含旧包 `assets/` 下带构建指纹、新包中已不存在的 JS、MJS 和 CSS 普通文件。网关在访问检查通过后按完整路径匹配 GET 和 HEAD，请求参数不参与匹配。命中的旧资源返回 `Cache-Control: no-store`。同名文件、普通 404 和系统 API 沿用原有处理。

清单只在节点本地生成。5 分钟到期后 node-daemon 在下一轮主循环撤下清单，即使暂时连不上 system-config 也会清理。再次切版只保留刚切走的一版。入口移除、访问模式变化或 node-daemon 重启后不再沿用原清单。清理不会删除用于回滚的包。

NodeGateway 还提供几个本机入口：

| 端口 | 用途 |
| --- | --- |
| 2980（TCP） | rtcp 协议栈 `node_rtcp`，设备之间的隧道都连到这里；端口可在设备文档里改 |
| 3185 | 本机进程和容器访问其它节点上 Node Executor（节点上执行 Agent 命令的入口，3184 端口）的 SOCKS5 入口，只接受 `127.*`、`172.*` 来源的连接 |
| 3186（只听 `127.0.0.1`） | 本机系统服务访问其它 Zone 的 SOCKS5 出口，只能连对方 Zone 的 80 端口，经 rtcp 到达 |

### ZoneGateway：Zone 的对外入口

ZoneGateway 是 Zone 对外的访问入口，负责公网访问、TLS 终止和按子域名路由。它通常就是 OOD，也可以是一台只做入口的节点，例如一台有公网 IP 的廉价云主机（OOD 列表里用 `#` 前缀表示，见[内核流程：启动引导](flow-boot.md)）。

ZoneGateway 和 NodeGateway 是同一个程序，入口相关的配置有两段：

- `zone_gateway_http`：在 80 端口接收 HTTP，交给同一个 `node_gateway` 服务。所有节点的静态配置里都有它。
- `zone_tls`：在 443 端口终止 TLS，证书覆盖 `<Zone 主机名>` 和 `*.<Zone 主机名>`，ALPN 提供 `h2` 和 `http/1.1`，解密后同样交给 `node_gateway`。这一段由调度器写进每个节点的 `gateway_config`：只有 Zone 使用 SN，或配置了域名托管方式时才生成。

也就是说，每个节点都具备 ZoneGateway 的能力，路由规则和 NodeGateway 完全相同，只是多了一个 TLS 协议栈。哪个节点实际充当 ZoneGateway，取决于外部流量被送到哪里：Zone 域名解析到的设备，或 SN 转发的目标。Zone 文档里的默认 ZoneGateway 是 OOD 列表中第一个可以作为入口的设备，调度器生成中继路径时也用它。浏览器访问 Zone 的路径是：

```text
浏览器 --HTTPS--> ZoneGateway（TLS 终止） --> node_gateway --本机或 rtcp--> 服务
浏览器 --HTTPS--> SN（按域名转发，不解密） --rtcp--> ZoneGateway（TLS 终止） --> ...
```

第二条路径是网关已向 SN 报告自有证书之后的情形，之前的情形见下文“SN 中继”。

子域名的分配来自调度器：`sys.<Zone 主机名>` 指向 control-panel，Zone 主机名本身、`www`、`homestation` 默认也指向它；`share`、`s3` 指向 nfs-server（分享链接和对象桶的 S3 兼容入口）；`aiws-<工作区 id>.<Zone 主机名>` 指向 AiWorkspace 服务；应用按自己声明的子域名暴露。

证书由网关自动申请和续期（ACME，DNS-01 挑战）。调度器按 Zone 的域名托管方式生成 `acme` 配置：使用 SN 的默认域名和 SN 托管的自有域名用 `sn-dns`，把挑战写到 SN；DNS API 托管用 `dns-api`，把挑战写到 DNS 服务商；上传的证书不生成 `acme`，系统不续期（见[自备证书](../../sdk/zh_CN/enterprise/custom-cert.md)）。Zone 使用 SN 时，还生成 `self_cert_report`：网关的 TLS 栈为 `<Zone 主机名>` 和 `*.<Zone 主机名>` 都加载到有效证书后，向 SN 报告“这些域名由我自己的证书服务”，SN 据此改变转发方式（见下一节）。

### SN 中继：没有公网入口时

SN（Super Node）是公网上的协助节点，SN 服务也在 cyfs-gateway 仓库里实现。节点的接入方式不是 `wan`（固定公网 IP）时，NodeGateway 与 SN 分配的中继保持一条 rtcp 长连接（keep tunnel）。外部请求到达 SN 后，SN 按域名查到目标设备，在这条隧道上反向打开连接，进入节点：

- HTTPS，网关已经报告自有证书时：SN 只看 TLS 握手里的域名，把原始 TLS 流量经 rtcp 转到节点的 443 端口，由节点终止 TLS。SN 不持有 Zone 的证书私钥，看不到 HTTPS 的内容。
- HTTPS，网关还没有报告时：默认域名 `<用户名>.web3.<SN 域名>` 本身由 SN 用自己的通配证书终止 TLS，再以 HTTP 经 rtcp 转到节点的 80 端口，这段时间 SN 能看到请求内容；默认域名下的子域名和自有域名，这时不能经 SN 用 HTTPS 访问。
- HTTP：转到节点的 80 端口。这一端口由 `node_gateway` 在 rtcp 栈内直接处理，所以它能看到来访者的 rtcp 身份。
- rtcp：其它设备可以经 SN 中继与节点建立 rtcp 隧道，外层隧道仍以目标设备的身份端到端加密。

`node_rtcp` 的规则限制了来自本 Zone 以外的对端（包括 SN）能访问什么：只能到 80 和 443，其它端口一律拒绝。同 Zone 的设备不受这一限制，本节点按对方请求的目标地址和端口代为连接。Node Executor 的 3184 端口另有一份设备白名单。

SN 的信任边界在于域名：网关报告自有证书之后 SN 不能解密流量，但它掌握默认域名的解析，理论上可以替这个域名申请证书。不想依赖这一点的用户应使用自有域名，或者让 Zone 有一个公网可达的 ZoneGateway。

## 核心机制

### tunnel 框架：用 URL 表达链路

cyfs-gateway 把各种建立连接的方式统一成 tunnel，用 URL 描述，格式是 `<scheme>://[<参数>@]<remote>/<target>`：`remote` 是先到达的对端，`target` 是到了之后再访问的目标。例如：

| URL | 含义 |
| --- | --- |
| `tcp:///127.0.0.1:3200` | 没有 remote，用本机 TCP 直接连 `127.0.0.1:3200` |
| `rtcp://ood2.example.zone/:3200` | 先建立到设备 `ood2` 的 rtcp 隧道，再让对端访问它本机的 3200 端口 |
| `rtcp://<bootstrap>@ood2.example.zone/:3200` | 先按百分号编码的 `<bootstrap>` URL（例如经 SN）建立底层连接，再在其上建立到 `ood2` 的 rtcp 隧道 |
| `socks://user:pass@127.0.0.1:1080/...` | 经 SOCKS5 代理 |

内置的 scheme 有 `tcp`、`udp`、`tls`、`quic`、`socks`、`ptcp` 和 `rtcp`、`rudp`。各自能力不同：例如 `tls`、`quic` 只支持流，`udp` 只支持数据报。`rtcp` 与其它协议不同的地方是它有设备级的复用（同一对设备共用一条隧道）、有自己的监听栈，并支持长期保持（keep tunnel），更接近“一条长期存在的设备间链路”，而不是一次性的出站连接。上层的转发命令、HTTP 上游、SOCKS 服务都通过同一个 `TunnelManager` 按 URL 建立连接，新增一种协议只要实现 tunnel 接口并注册 scheme。

> **规划（部分实现）：** “先借一条底层连接、再在其上建立外层隧道”的嵌套写法，目前只有 rtcp 实现了；作为所有协议通用的组合方式还在规划中。

### 配置模型：stack、server 与 process chain

cyfs-gateway 的配置由几类对象组成：

- stack：一个监听端口和协议，如 `tcp`、`tls`、`udp`、`quic`、`rtcp`。连接进来后，交给它的 hook point 上的规则处理。
- server：处理请求的服务，如 `http`（BuckyOS 的 `node_gateway`）、`dir`（静态目录）、`socks`、`dns`。
- collection：规则里使用的数据表，可以从 JSON 文件加载。BuckyOS 把 `node_gateway_info.json` 的各部分加载成 `APP_INFO`、`SERVICE_INFO`、`ROUTES`、`NODE_ROUTE_MAP`、`TRUST_KEY`、`NODE_INFO` 等表。
- process chain：写在 hook point 上的规则脚本。

process chain 是一门嵌在网关里的规则语言，不是通用脚本语言。宿主（某个 stack 或 server）决定在哪个时机执行、注入哪些变量（如 `REQ.host`、`REQ.path`、`REQ.dest_port`、`REQ.source_device_id`）、允许调用哪些命令；脚本读写这些变量，做判断和变换，最后给出一个结构化的结果，由宿主执行。一条 chain 由若干带优先级的 block 组成，block 之间共享 chain 的变量，可以用 `exec` 调用另一个 block。常见的结果有：

- `server <名字>`：交给某个 server 处理；
- `forward <URL>`，或带候选组的 `forward round_robin --map ... --backup-map ...`：经 tunnel 框架转发；
- `call-server`、`redirect`、`reject`、`error`：调用服务、重定向、拒绝、返回错误。

例如 3180 端口的协议栈只有一句规则 `return "server node_gateway";`，把所有连接交给 `node_gateway`；`node_gateway` 的规则再按主机名和路径找到应用或服务，最后转发。完整的命令列表见 cyfs-gateway 的[命令参考](https://github.com/buckyos/cyfs-gateway/blob/main/doc/reference.md)。

## 服务选择：一个请求怎样找到实例

节点上的服务调用 `http://127.0.0.1:3180/kapi/verify-hub`，请求怎样到达某个节点上的 verify-hub？选择分三层，每层由不同的组件负责。

第一层，选提供者节点。调度器根据服务实例的上报生成服务信息：只有状态为运行、且 90 秒内有存活证明的实例才算可用，同一服务的信息通常至少间隔 30 秒刷新一次。网关配置里的 `service_info.<服务名>.selector` 记录每个提供者节点的端口和权重。[禁用系统服务](system-services.md#启用和禁用)时，调度器在处理变更的当轮撤下该服务的选择器和相关子域名入口，无需等待下一次定期刷新。

第二层，选到某个节点的路径。调度器为每个节点单独生成一份路由表 `routes`，同一个目标节点在不同出发节点的表里可以不同：同一局域网的节点优先直连，在外地的节点可能只能走中继。到每个目标节点至多三条候选：

| 候选 | 优先级 | 什么时候有 |
| --- | --- | --- |
| `direct`：`rtcp://<目标>.<Zone 主机名>/` | 10 | 有直连的证据：目标有所有者签名的公网 IP、最近一次探测可达、双方都有全球 IPv6、目标的接入方式公网可达（`wan`、`wan_dyn`、`portmap`）、双方在同一个 `net_id`，或可经共同的 OOD 推断在同一局域网 |
| `via-sn`：经 SN 中继 | 30 | Zone 有 SN，且出发节点和目标都不是 `wan` |
| `via-zone-gateway-<名字>`：经 ZoneGateway 中继 | 40 | OOD 列表里有可作中继的入口节点（第一个能做入口、且带 IP 或接入方式公网可达的条目），且它既不是出发节点也不是目标 |

中继候选的 URL 是 `rtcp://<百分号编码的中继 URL>@<目标>.<Zone 主机名>/`（写法见上文“tunnel 框架”）。排在前面已经有候选时，后加的中继候选标为备用（`backup`）：有直连时两种中继都是备用，没有直连时经 ZoneGateway 的那条是备用。网关的规则把各提供者节点的主候选放进一组、备用候选放进另一组，然后执行：

```text
forward round_robin --map $primary_peers --backup-map $backup_peers \
        --group "service:${SERVICE_ID}" --next-upstream "error,timeout" --tries 3;
```

含义是：在主候选里按权重轮询；建立连接时出错或超时，才尝试下一个候选，主候选都不可用时才用备用；一次请求最多尝试 3 个候选；失败记录按服务分组，互不影响。只在建立连接阶段切换，请求已经发出后不做透明迁移。目标节点就是本机时，直接转发到 `127.0.0.1:<端口>`。

第三层，选 IP。一条 rtcp 候选只写设备名，具体用哪个 IP 由 rtcp 和名字解析库决定：先解析出候选 IP（设备文档里写了固定 IP 时只用这些；否则用名字解析的结果，目标是已确认的同 Zone 设备时再合并 system-config 里该设备上报的地址），按本机记录的历史 RTT 和失败次数排序，然后像 Happy Eyeballs 那样并发尝试：第一个立即开始，之后每 250 毫秒再启动一个，先完成 rtcp 握手的胜出。为了让网关能查到设备上报的地址，node-daemon 在启动完成后把本机 3180 注册为网关的名字解析来源，请求会经 3180 到达 system-config。在不运行 system-config 的节点上，这个查询本身也要经 rtcp 才能到达 OOD；为了不形成“解析要先连上、连上要先解析”的回环，node-daemon 把路由表里的目标和中继写进网关配置的 `name_client.zone_locker_bypass`，解析它们时跳过这一来源。

这样分层的一个重要约束是：网关只在显式给出的候选里选择，从不自己“发明”一条中继路径。所以排查时先看路由表里有没有预期的候选：表里没有直连候选，请求不走直连就是正确的；表里有却没走，再查网关和隧道。

> **规划（部分实现）：** 调度器已经为每个目标生成 `did_ip_hints`（直连可用的 IP 及其来源），写在 `node_gateway_info.json` 里，但网关目前还不读取它，IP 候选仍来自上面所说的名字解析。按 RTT、成本、故障转移等策略选择提供者的标准选择器也还在规划中，目前调度器只生成单实例和带权重的多实例两种服务信息。

## 配置从哪里来

### 文件结构

网关进程启动时读 `$BUCKYOS_ROOT/etc/cyfs_gateway.yaml`，它按顺序包含以下文件：

| 文件 | 来源 | 内容 |
| --- | --- | --- |
| `node_gateway_params.json` | node-daemon 按本机设备文档写入 | 本机设备 DID 和 rtcp 端口，作为模板参数 |
| `user_gateway.yaml` | 用户 | 自定义配置，与后面自动生成的配置冲突时被覆盖 |
| `boot_gateway.yaml` | 随系统安装（源文件 `src/rootfs/etc/boot_gateway.yaml`） | 静态部分：各协议栈、`node_gateway` 服务及其全部路由规则、数据表的定义；它自己再包含 node-daemon 生成的 `cross_zone_socks_params.json`（跨 Zone 出口的凭据） |
| `node_gateway.json` | node-daemon 写入，内容来自调度器 | 动态部分：ZoneGateway 的 TLS 栈、ACME、证书上报、静态网页应用的目录服务、需要长期保持的隧道、名字解析例外名单 |
| `post_gateway.yaml` | 用户 | 自定义配置，覆盖前面的一切 |

合并规则是：后面的文件覆盖前面的同名标量，对象逐层合并，数组追加（相同的元素不重复）。规则读取的数据表另外放在 `node_gateway_info.json`（路由与服务表）和 `node_executor_acl.json`（Node Executor 白名单）里。

### 调度器生成，node-daemon 落地

调度器为每个节点生成两份配置，写进 system-config（`src/kernel/scheduler/src/system_config_agent.rs`、`zone_route_builder.rs`）：

- `nodes/<节点名>/gateway_info`：`node_info`（本节点名、Zone 主机名、跨 Zone 时使用的中继）、`app_info`（子域名到应用或服务）、`service_info`（服务到提供者节点）、`routes`（到其它节点的路径候选）、`node_route_map`（每个节点一条 rtcp URL，`routes` 里没有某个节点时的后备）、`trust_key`（校验登录令牌的公钥）和 `did_ip_hints`。
- `nodes/<节点名>/gateway_config`：按 Zone 的域名托管方式生成的 `zone_tls`、`acme`、`self_cert_report`，以及静态网页应用的目录服务。

node-daemon 在主循环里（约每 5 秒一轮）拉取这两份配置：`gateway_info` 有变化就写进 `etc/node_gateway_info.json`；`gateway_config` 与需要保持的隧道目标、名字解析例外名单合并后写进 `etc/node_gateway.json`，有变化就通知网关重新加载；需要保持的隧道集合变了，则重启网关。读不到 system-config 时，网关继续使用已有的文件。

启动阶段调度器还没有运行，node-daemon 自己先写一份最小的 `node_gateway_info.json`：system-config 指向所有 OOD，到每个 OOD 有直连和经 SN 的候选。调度器上线后覆盖它。两份配置写的是同一个文件、被同一套规则读取，网关不区分“启动模式”和“正常模式”。详见[内核流程：启动引导](flow-boot.md)。

本机网关还有一个控制接口 `http://127.0.0.1:13451`，只接受用网关本地私钥签发的令牌。node-daemon 用它查询隧道状态（结果作为网络观测写进本机的设备信息，供调度器判断直连证据）和注册名字解析来源。

## 对应实现

- `src/rootfs/etc/boot_gateway.yaml`：静态网关配置与全部路由规则
- `src/rootfs/etc/cyfs_gateway.yaml`、`user_gateway.yaml`、`post_gateway.yaml`、`node_gateway.json`、`node_gateway_params.json`：配置入口与各层文件的初始内容
- `src/kernel/scheduler/src/system_config_agent.rs`：`gateway_info`、`gateway_config` 的生成，服务选择器，ACME 与 TLS 栈配置
- `src/kernel/scheduler/src/zone_route_builder.rs`：按出发节点生成路径候选与 `did_ip_hints`
- `src/kernel/scheduler/src/scheduler.rs`：服务实例存活判断与服务信息刷新间隔
- `src/kernel/node_daemon/src/node_daemon.rs`：拉取并落地网关配置、重新加载与重启网关
- `src/kernel/node_daemon/src/static_web.rs` 绑定 Web 包目录、缓存策略与包对象 ID，生成和回收上版资源清单
- buckyos-base 的 `src/buckyos-http-server/src/dir_server.rs` 和 cyfs-gateway 的 `src/components/cyfs-gateway-lib/src/server/dir_server.rs` 负责条件请求和静态资源缓存
- `src/kernel/node_daemon/src/boot.rs`：启动期的路由表、长期隧道目标、名字解析例外名单、跨 Zone 出口凭据
- `src/kernel/node_daemon/src/gateway_name_provider.rs`：把 3180 注册为网关的名字解析来源
- `src/kernel/node_daemon/src/gateway_tunnel_probe.rs`：经控制接口查询隧道状态
- `src/kernel/node_daemon/src/sn_zone_info.rs`：SN 中继的选择
- `src/kernel/buckyos-api/src/runtime.rs`：服务地址的选择、`DEFAULT_NODE_GATEWAY_PORT`
- cyfs-gateway 的 `src/components/cyfs-gateway-lib/src/tunnel.rs`、`tunnel_mgr.rs`：tunnel 框架
- cyfs-gateway 的 `src/components/cyfs-gateway-lib/src/stack/`、`src/components/cyfs-gateway-lib/src/server/`：各协议栈与服务
- cyfs-gateway 的 `src/components/cyfs-process-chain/`：process chain 语言
- cyfs-gateway 的 `src/components/cyfs-gateway-app-lib/src/config_merger.rs`：配置文件的包含与合并
- cyfs-gateway 的 `src/components/cyfs-sn/`：SN 服务
- cyfs-gateway 的 `src/web3-gateway/web3_gateway.yaml`：SN 一侧的网关配置，按 TLS 域名转发、上报自有证书前后的两种 HTTPS 处理

cyfs-gateway 仓库里的相关文档：[tunnel 框架](https://github.com/buckyos/cyfs-gateway/blob/main/doc/tunnel%E6%A1%86%E6%9E%B6.md)、[process chain 核心模型](https://github.com/buckyos/cyfs-gateway/blob/main/doc/process_chain_core_model.md)、[命令参考](https://github.com/buckyos/cyfs-gateway/blob/main/doc/reference.md)。

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [网络与访问](../../design/arch/06_network_and_gateways.md)
- [Gateway 架构问题](../../design/arch/gateway/readme.md)
- [Zone 的集群化](<../../design/arch/gateway/Zone集群化.md>)
- [服务的多链路选择](<../../design/arch/gateway/服务的多链路选择.md>)
- [BuckyOS Service Selector](<../../design/arch/gateway/service selector.md>)
- [Boot Gateway 配置生成逻辑](<../../design/arch/gateway/boot_gateway的配置生成.md>)
- [zone route 构造的测试要点](<../../design/arch/gateway/test zone_route_build.md>)
- [SN（Super Node）](../../design/arch/gateway/SN.md)
- [Zone Boot Config 与 ZoneGateway](<../../design/arch/gateway/zone-boot-config与zone-gateway.md>)
