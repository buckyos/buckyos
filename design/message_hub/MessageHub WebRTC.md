# MessageHub 语音、视频通话与 OOD 选点

2026-12-27 · 方案研究 · 基于 buckyos `54325e5a7`。下文的 `call.*`、通话票据、OOD 能力发布和群视频转发均为建议，尚未接入 MessageHub。附带的[本机实验](./webrtc-probe.mjs)可以独立复现选点。

## 1. 建议先做什么

让每次通话从**实际参会者愿意提供的 OOD** 和群宿主 OOD 中选一个临时协调节点。原会话决定谁能来，协调节点决定信令往哪里发。分别验证信令和媒体路径。媒体质量相近时优先让同一台 OOD 同时协调和转发。

| 场景 | 协调 OOD 做什么 | 音视频走哪条路 |
| --- | --- | --- |
| 两人原生私聊 | 接入两端、交换连接描述和 ICE 候选、处理重连 | 浏览器间 WebRTC 直连优先，穿透失败走经过授权的 TURN 中继 |
| 多人原生群会话 | 维护在线终端和订阅，优先选同时能转发的 OOD | 每端向选择性转发服务器（SFU）发布音视频，按需订阅其他人 |
| 只能访问 OOD 的 HTTPS 入口 | 只要实测信令可达，仍可协调 | 双人照常尝试直连或 TURN。群聊需另找受信任且可达的媒体节点 |

双人直连时，换协调 OOD 主要影响接通和重连耗时。群聊中 OOD 在媒体路径上，选点才直接影响每句话的传输时间。两者分开，可以让只有家庭宽带、没有公网媒体端口的成员也贡献协调能力。控制权、信令与媒体是三项职责，首版可部署在同一台机器上。

**首个可交付版本建议限定为登录中的 Desktop 浏览器、原生人对人私聊，语音和视频一起做。** 同步用三个单 OOD 的 Zone 验证群选点，随后做 3–4 人群通话。人数是试点范围。暂不把 Agent、第三方消息隧道、外部访客、移动端锁屏来电和录制纳入首版。

## 2. 本机验证

### 2.1 三个终端如何选同一个节点

用三个独立 AIWorkspace 进程分别模拟 X、Y、Z，每个进程创建同一批测试用户。三个 Chromium 页面各发起三条仅接收音频的 WebRTC 连接。每条路径经过独立的本地 UDP 转发器，双向各注入约一半目标时延，丙到 Z 的 UDP 全部丢弃。HTTP 信令不受干预。浏览器从已选 ICE 候选对读取往返时延（RTT）。不采集麦克风或摄像头。

| 候选 | 甲 / 乙 / 丙设定 RTT，ms | 第一轮实测，ms | 第二轮实测，ms | 判定 |
| --- | --- | --- | --- | --- |
| X | 10 / 15 / 140 | 10 / 15 / 141 | 11 / 15 / 140 | 平均约 55 ms，最慢 140–141 ms |
| Y | 50 / 60 / 70 | 50 / 61 / 70 | 50 / 61 / 71 | 全员连通，最慢 70–71 ms，两轮均胜出 |
| Z | 31 / 42 / 阻断 | 31 / 42 / 超时 | 30 / 42 / 超时 | 信令成功，但无法为全员转发 |

九条路径都有 SDP 应答，八条完成 ICE 和 DTLS 建连。按平均延迟选 X 会牺牲丙。按最慢一端的 RTT 选 Y，可以避免这个问题。Z 仍可能适合只做协调。这里验证了浏览器能区分信令和媒体可达性，并按测量值选点。**没有经过真实 Zone 网关、NAT 或 TURN，也没有测出带宽、音质或生产接通率。** 脚本只取首个可用 RTT，3.5 秒超时用于制造明确的失败样本。

复现时在仓库根目录运行以下命令。实验使用 Node.js 24、Desktop 已安装的 Playwright 和 Chromium、默认 Cargo target 目录。脚本只启动本机临时进程，退出时清理其测试数据。

```bash
cargo build --manifest-path src/Cargo.toml -p aiworkspace --bin aiworkspace
node design/message_hub/webrtc-probe.mjs
```

### 2.2 双人媒体和现有语音服务

- 另一次同机验证用 Chromium 156 的模拟麦克风和摄像头连接两个 `RTCPeerConnection`，`iceServers: []`，双方选中 host 候选。初次协商后 3 秒内没有应用层信令，双方收到的 Opus 包都从 89 增至 240，VP8 解码帧分别从 35、34 增至 95、94。主动 ICE restart 后确认 offer 的 ufrag 改变，双方仍连接，解码帧继续增长。这支持信令短断时先保留直连，未模拟物理断网。
- 在 `src/` 执行 `cargo test --offline --locked -p aiworkspace --test voice -- --test-threads=1`。首次运行时有两个用例通过。多人混音用例在听众切换到发言者时失败，见 `src/frame/aiworkspace/server/tests/voice.rs:299`。客户端只改了收发方向，answer 却触发未请求的 ICE restart。相同命令复跑 3 项通过，1 项负载测试按原标记忽略。根因未定。复用前单独覆盖方向切换、原连接已被服务端回收、主动 ICE restart 三种情况，避免把新连接的 answer 交给旧连接。

## 3. 现有系统能承担哪些工作

以下是代码核对结果。路径相对 buckyos，带 `../` 的指向同级仓库。

| 入口 | 可复用的能力和边界 |
| --- | --- |
| `src/frame/msg_center/src/msg_center.rs` 的 `derive_session_id`、`decide_inbox_kind`、`handle_post_send`，`group_types.rs` 的 `session_key` | 私聊默认键是各自的 `dm:<对端 DID>`。具名会话用 `to_session`。群有规范的 MailboxAddress。原生收件策略区分正常、请求箱和丢弃 |
| `src/frame/msg_center/src/group_service.rs`、`group_types.rs`、`group_push.rs` | 宿主掌握成员、会话可见性、禁言、允许的客户端和 Hook。跨 Zone 群更新有合并、重试与补拉，适合邀请和结果。远端加入的群不能只看本地可写标志 |
| `src/kernel/buckyos-api/src/cross_zone_auth.rs`、`cross_zone_client.rs`，`src/frame/msg_center/src/owner_session.rs` | `canonical_zone_of` 可解析用户和群的托管 Zone。跨 Zone 客户端有目标登录、RTCP 隧道和 HTTPS 回退。现有 msg-center 跨 Zone 授权范围只有 `MsgInbox`、`MsgGroup`，新通话接口需要显式授权 |
| `src/kernel/scheduler/src/system_config_builder.rs`、`src/kernel/buckyos-api/src/msg_center_client.rs`，`../buckyos-base/src/name-lib/src/zone.rs` | msg-center 默认单实例、HTTP 暴露。`ZoneDocument.oods` 还会列出只当网关的设备，先检查 `node_type.is_ood()`。不能推定每台 OOD 都有可用的通话服务 |
| `src/frame/aiworkspace/server/src/{media,mixer,session}.rs`，`src/frame/desktop/src/app/aiworkspace/session/{voice,channel}.ts` | 已有 str0m、Opus、心跳、麦克风处理、授权和混音测试。服务端使用 ICE-lite、本机 UDP host 候选、默认 4122，无 TURN。课堂混音会写录音，默认最多混入 4 个发言者。MessageHub 应隔离录制、课堂权限与端口，不能直接复用课堂房间 |
| `src/frame/desktop/src/app/messagehub/{ConversationView,MessageHubView}.tsx`、`api/store.ts`，`src/frame/desktop/src/api/zone_link.ts` | 已有会话入口、原生绑定、事件订阅和恢复逻辑。视图卸载会停掉相应同步，约 20 秒的摘要轮询不适合承担来电。通话管理应跟随登录身份 |
| `../BuckyOSApp/src-tauri/ios/ClientPlugin/Sources/ClientPlugin/ContentView.swift` 和 `../BuckyOSApp/src-tauri/gen/android/app/src/main/java/com/buckyos/buckyosapp/content/ContentView.kt` | 目前仅允许可信 Zone HTTPS 页面请求纯麦克风，视频和组合请求会被拒。移动端需单独处理相机权限、音频路由、后台唤醒和系统来电界面 |

## 4. 谁授权，谁负责协调

**通话归属。** 每次发起生成不可猜测的 `call_id`。私聊绑定排序后的两个用户 DID 和可选的原始 `to_session`，由发起人的 msg-center 管理本次通话。群绑定 `group_did` 和原始可选 `to_session`，由群宿主按规范会话键管理。跨端不使用本地 UI 的会话 ID 匹配。私聊双方同时拨出时，各自核验对方的来电，若同一会话的两个邀请都有效且尚未接通，双方都保留 `call_id` 字典序较小的邀请，取消另一个。已接通的优先。

**授权。** 私聊在被叫所属 Zone 先执行联系人策略。只有正常收件且允许来电时才响铃，请求箱静默，拉黑直接丢弃，尊重免打扰。群宿主检查会话有效、本人是当前参与者、允许该客户端、可读且通过读取 Hook。单有 `group.read_all` 不授予入会权。发起和发布媒体还要满足发言与禁言策略。`hook_dependent` 需由宿主对具体通话行为作出决定，无法判断时拒绝相应操作。撤权、退群和归档应立即通知协调节点与媒体节点，停止订阅或发布并拒绝续票。

**一次呼叫。** 以下是建议的跨 Zone 顺序，归属方在选出 OOD 前已可处理接听。

```mermaid
sequenceDiagram
    participant A as 发起端
    participant H as 通话归属方
    participant B as 受邀者的 msg-center
    participant U as 接听端
    participant C as 候选 OOD
    A->>H: 经本 Zone 发起，校验会话权限
    H->>B: 原生邀请和短时来电提示
    B->>U: 提示刷新，本地鉴权拉取来电
    U->>B: 接听并绑定终端
    B->>H: 核验成员、原子认领
    H-->>A: 候选与一次性探测票
    H-->>U: 经本 Zone 返回候选与探测票
    par 终端并行探测
      A->>C: 信令探测，群聊另测媒体
      A-->>H: 报告结果
    and
      U->>C: 信令探测，群聊另测媒体
      U-->>H: 报告结果
    end
    H->>C: 给胜出者预留资源并签发租约
    H-->>A: 节点、任期和终端票据
    H-->>U: 节点、任期和终端票据
    A->>C: 建立信令
    U->>C: 建立信令
    alt 双人
      A->>U: WebRTC 直连或经 TURN
    else 群聊且该 OOD 提供 SFU
      A->>C: 发布和订阅音视频
      U->>C: 发布和订阅音视频
    end
```

同一个用户的多个设备可以同时响铃。归属方按 `(call_id, user_did)` 原子认领首个接听终端，其他设备收到“已在其他设备接听”，不占探测名额。一个终端消铃只作用于本端，显式拒接才代表该用户。群聊拒接或离开不结束其他人的通话。群聊优先发会话内“加入”卡片，避免给全群所有设备持续响铃。第一版群聊从开始就按 SFU 建房，避免第三人加入时切换拓扑。

## 5. 如何选“大家连接最快”的 OOD

### 5.1 候选来源与测量

1. **缩小候选集。** 从发起人、已接听成员各自的 Zone 和群宿主 Zone 收集自愿承载的 OOD。每个 Zone 首版最多报一个实际运行的实例，按设备 DID 去重。候选声明包含 `zone_did, device_did, signal_url, roles, available_egress, free_slots, expires_at`。归属方核验设备与 Zone 的关系、服务端点、声明有效期、参会各方的信任策略和配额。单纯列在 Zone 文档、能登录或能响应网关均不足以入选。
2. **限制探测开销。** 首轮最多 3 个候选，优先保留归属方、近期全员成功的节点及不同网络的备选。探测成本为终端数乘候选数。过期缓存仅用于排序。被叫确认前不向其他成员的 OOD 暴露终端地址，不打开被叫端麦克风和摄像头。只探测已核准的服务端点，拒绝聊天内容指定的任意 URL。参与集合按发起端和本轮已接听的终端冻结，不等离线群成员。
3. **信令实测。** 从终端走实际部署路径，单独测冷启动到认证后 `welcome` 的耗时，再取 3 次应用层 ping/pong 的中位 RTT。浏览器经代理访问时测整个代理路径。已有服务间隧道测量仅用于排序预热。首版试设 800 ms 选点预算，未完成就复用已验证的归属方入口开始信令，避免先排队测速再响铃。
4. **群媒体实测。** 只对有 SFU 能力、信任和余量合格的候选并行做短时 WebRTC 探测，采用实验中的 `recvonly` 协商或等价探测房间，禁止订阅真实流。与正式会话共用入口、地址族和 TURN 策略。验证 ICE 和 DTLS，记录直连或中继、建连时间、`transport.selectedCandidatePairId` 对应的 `currentRoundTripTime × 1000`。读不到 RTT 标记为未知，不能记成 0。缺样时可再测或改用所有候选同口径的建连耗时。探测后释放未选连接和 TURN 分配。[W3C WebRTC Stats](https://www.w3.org/TR/webrtc-stats/)
5. **汇总。** 客户端向归属方上报绑定本轮随机挑战的测量结果，候选也回报连通状态与最新余量。群媒体探测可从一开始就并行收集直连与中继候选，2 秒检查首批结果，最多等待 5 秒。已接听者缺报告时优先检查其信令、重试或说明此人尚未连通。不得静默删掉最慢成员来提高评分。所有超时值均为待测参数。

### 5.2 排序和回退

按角色分别筛出**全员连通、授权通过且满足本次负载**的节点。协调 OOD 要能为全员传递信令。群媒体节点要能与全员建 WebRTC 连接，如果协调 OOD 能代传其媒体信令，就不要求每个终端直连该媒体节点的 WSS。双人通话只做信令排序。群聊先选媒体，再选协调。

| 角色 | 从左到右依次比较，越小越好 |
| --- | --- |
| 协调 | 最慢端首次认证耗时、最慢端稳态 RTT、全员平均 RTT、能否与已选媒体节点同机（同机优先）、设备 DID |
| 群媒体 | 最慢端媒体 RTT、全员平均媒体 RTT、最慢端建连耗时、设备 DID |

用相同的采样窗口。若有多个独立 RTT 样本，先取每条路径中位数。可将 5 ms 以内的测量差距视为接近，逐项保留距离本项最优值 5 ms 以内的候选，再比较下一项。实验脚本采用精确排序，不设容差。通话中已有健康连接则优先保留。这个目标保护最慢参会者，不能用来推算口到耳延迟。业务在意最远两人交谈时，可同时记录两条最大 RTT 之和的一半作为对称路径下的网络估计，另测编解码、抖动缓冲和渲染。

归属方依次尝试预留带宽和房间，收到确认后才发布 `{call_id, epoch, coordinator, media_target, lease_until}`。其他端接受同一份结果，避免各自选出不同的房间。预留失败就试下一名。仅一台候选时也做可达性检查。无公共信令入口时可经各自的 msg-center 代理到归属方。群聊若仅带宽不足，先减少订阅或改语音。若没有全员可达的媒体路径，则尝试已获各方授权的托管 SFU，仍失败时明确提示。双人模式继续独立尝试 ICE。

### 5.3 通话中换网、加人和故障

- 接通后每 5 秒取一次统计，观察丢包增量、抖动、解码停顿、可用发送码率和节点出口余量。丢包或带宽不足先降视频层、帧率和订阅数，保护语音。短探测不足以预测持续吞吐量。正常通话不为几毫秒差距迁移。
- 新加入者先连当前节点并检查容量。失败先为该端试 TURN，仍不通才对新集合重测。候选重排失败时保留已有通话，向新成员显示原因。用户离开不必撤下其 OOD，能否续租取决于节点授权。
- 协调 OOD 可试用 15 秒租约，每 5 秒续约。失联后归属方撤销或等旧租约过期，递增 `epoch` 并通过各自 Zone 发布新节点。旧控制帧和票据失效。信令迁移时保留健康的双人媒体连接。同一对端切换网络先做 ICE restart，更换 SFU 时建立新的 PeerConnection，收到首帧后关闭旧连接。突发宕机时会有中断。
- 群宿主或私聊归属方失联时冻结新接入、换主和升权。已授权媒体限时续用，备用节点无权自行放行。SFU 在授权到期时断流。双人直连须由客户端本地计时，过期后主动关闭连接，协调 OOD 无法强行切断已建立的直连。首版活动状态只存内存，归属进程重启即终止旧通话，重拨产生新 ID，历史邀请不得重建旧房间。若需跨重启恢复，再设计带版本的持久记录、迁移和旧任期隔离。

## 6. 接口、消息与安全边界

### 6.1 业务协议草案

| 建议入口 | 请求与结果 |
| --- | --- |
| `call.start` | 原生会话目标、可选 `to_session`、音频或视频、幂等键。返回通话 ID、归属方、邀请截止时间和版本 |
| `call.list_active`、`call.get` | 按当前用户读取可见通话和最新快照。必须支持登录、切前台、事件丢失及网络恢复时补查 |
| `call.accept`、`call.decline` | 通话 ID、终端 ID、期望版本和幂等键。返回认领结果、探测授权或已在别处接听 |
| `call.report_probe`、`call.join` | 提交本轮结果，取得已确认的协调节点、媒体策略、任期、终端票据及必要的短期 ICE 配置 |
| `call.leave`、`call.end` | 离开本端或由有权者结束整场通话。重复结束返回同一终态，避免重复写摘要 |
| `/kapi/msg-center/calls/ws` | WSS 首帧 `hello` 认证后返回 `welcome` 和快照，承载在线状态、心跳、定向 SDP、ICE 候选、撤权和重连 |

状态按 `ringing → connecting → active → ended` 推进。无人接听、忙线、拒绝、取消、失败是结束原因。建议响铃 30 秒，与群会话内“仍可加入”的有效期分开。接听成功不等于已有媒体，按首个可播放远端媒体事件统计接通。写操作按操作者和幂等键去重，版本冲突拉最新快照，过期邀请不响铃。

- **会话历史**沿用 `chat` / `group_msg`、原来的 `to` 和 `to_session`，用文本和 `content.machine.intent` 表示邀请、结果，老端可读文本。仅保存通话 ID、类型、时间、必要的结果和时长。禁止把 `call_id` 放进 `machine.data.session_id`，该字段会影响现有消息归档。保留意图由服务端生成，普通消息不能伪造来电。接收方还要验证归属方、原始会话、收件策略和有效期。
- **响铃通知**由正常投递和已鉴权的跨 Zone 短时提示共同触发，按同一 ID 去重。提示先到也要先过收件和会话授权，未授权不显示。kevent 只发“有变化”，详情必须鉴权重读。不能依赖视图轮询、群同步延时或消息已读回执来确认接听。
- **实时信令**按 `call_id, epoch, from_endpoint, to_endpoint, pc_id, negotiation_id, seq` 定向。服务端从已认证连接确定发送者。按协商代次暂存先到的 ICE 候选，设置远端描述后再应用，过期或重复即丢弃。双端同时改轨采用 [Perfect Negotiation](https://www.w3.org/TR/webrtc/#perfect-negotiation-example)，建连使用 [Trickle ICE](https://www.rfc-editor.org/rfc/rfc8838.html)。断线按快照恢复，缺失旧 PeerConnection 时重新建连。

### 6.2 可信任哪些节点

通过本 Zone 的 `/kapi/msg-center` 调用业务接口。跨 Zone 复用 `CrossZoneClient` 登录目标服务，只为必要的远端邀请、入会核验、节点登记与租约方法逐项配置授权。建议评估独立 `MsgCall` scope，与 `hybrid_sso.rs`、`cross_zone_auth.rs`、verify-hub 和 `owner_session.rs` 联动，不能把整个 `call.*` 默认开放给 External 或继承所有群访客。协议能力协商失败时提示对端版本不支持。

- 浏览器访问候选只带面向该节点的短时票据，绑定通话、任期、用户、终端、用途、发布或订阅权限、失效时间与一次性随机值。探测票不能入会。检查 Origin、TLS、请求频率、帧大小与每用户并发数。主登录 token 不发给其他 OOD。票据不进 URL 或日志。[OWASP WebSocket 安全建议](https://cheatsheetseries.owasp.org/cheatsheets/WebSocket_Security_Cheat_Sheet.html)
- 双人端将 DTLS 指纹和对端身份、通话 ID、终端与协商代次通过双方已认证的归属通道独立绑定校验，防止协调 OOD 单独替换指纹。普通 P2P 会向对端暴露网络地址。隐私模式可限制为 `iceTransportPolicy: "relay"`，无可用中继就提示失败。WSS 直连候选本身也会暴露来源地址，需隐藏时同时走本 Zone 代理。[WebRTC 安全架构](https://www.rfc-editor.org/rfc/rfc8827.html) 和 [IP 地址处理](https://www.rfc-editor.org/rfc/rfc8828.html)
- TURN 转发加密包。普通 SFU 会终止每条 WebRTC 加密连接，具备访问媒体的能力，混音服务还需解码。媒体节点必须符合群策略和成员信任选择，默认不录音录像。若要让不受信的成员 OOD 也能承担 SFU，应另行验证 [SFrame](https://www.rfc-editor.org/rfc/rfc9605.html)、成员变更换钥和各端支持，在此之前不宣称群通话端到端加密。
- SDP、ICE、候选地址、TURN 凭据及逐端测量矩阵只在短期内存中处理，禁止写入消息、群日志或诊断正文。候选能力按需披露，不能为选点向所有成员摊开私有节点列表。

## 7. 媒体实现与部署成本

**双人。** 用同一个 PeerConnection 协商 Opus 和双方支持的视频编码，按需开关摄像头。ICE 同时收集直连和中继候选。自有公网节点或明确授权的 SN 可另部署 [coturn](https://github.com/coturn/coturn)，发放限时凭据并限制并发与流量，覆盖 TURN/UDP、TCP 和 TLS。TLS 443 要规划独立入口或四层分流。现有 CYFS RTCP 隧道、UDP 转发和 HTTPS 反代均不直接提供浏览器所需的 TURN 服务。[ICE](https://www.rfc-editor.org/rfc/rfc8445.html) 与 [TURN](https://www.rfc-editor.org/rfc/rfc8656.html)

**多人。** 建议先用仓库已有的 [str0m](https://docs.rs/str0m/0.24.1/str0m/) 跑小型 SFU 技术验证，语音优先转发 Opus，视频从单层、共同编码和限制订阅数开始。测关键帧请求、丢包重传、带宽估计、弱网下音频优先及移动端消耗。带宽受限的纯语音房可评估抽取 AIWorkspace 的混音与自声剔除，关闭录制和资产写入。混音引入解码和重编码，不能平移到视频。[RTP 拓扑比较](https://www.rfc-editor.org/rfc/rfc7667.html#section-3.7)

复用前还要核对 [str0m 的事件循环约束](https://docs.rs/str0m/0.24.1/str0m/#the-single-mutation-invariant)。每次修改同一个 `Rtc` 后，应读取 `poll_output` 直到 `Timeout` 再继续修改。现有 `media.rs` 的 `run` 在处理 UDP 输入后还会派发计时器事件，下一轮才调用 `drive`。需要单测覆盖这段顺序，目前没有证据表明它就是第 2 节重协商失败的原因。

若目标是尽快交付多人视频、分层订阅和弱网适配，建议同时以自托管 [LiveKit](https://docs.livekit.io/transport/self-hosting/deployment/) 为对照。此方案仍由通话归属方授权、OOD 协调入会，客户端用对应 SDK 直接连接选中的 SFU，复用其媒体信令，不再实现第二套 SDP 转发。代价是额外的服务、SDK、凭据、端口和升级维护。当前研究未引入任何新依赖。

**公网可达性。** 现有 AIWorkspace 从实际绑定的 socket 生成 host 候选，只能说明本地能监听。浏览器经 SN 打开页面，仍可能完全到不了 OOD 的 UDP 端口。公网 IPv4 或 IPv6、正确发布且实测可用的端口映射、带可达中继路径的媒体服务可分别验证。仅给客户端配置 TURN 无法让 TURN 服务器自动访问家庭内网中的私有 SFU 地址。无法提供可达媒体端点的 OOD 仍可参与信令候选。新增媒体端口需明确分配，不能占用 AIWorkspace 的 4122。[ICE-lite 的适用条件](https://www.rfc-editor.org/rfc/rfc8445.html#appendix-A) 和 [SFU 端口示例](https://docs.livekit.io/transport/self-hosting/ports-firewall/)

**带宽预算。** 设每人发送一路合计 `b` Mbps 的音视频，`N` 人全订阅。全网状连接每端上传约 `(N−1)b`，共 `N(N−1)/2` 条连接。SFU 每端上传约 `b`，节点入口约 `Nb`、出口约 `N(N−1)b`。按 1 Mbps 和额外 30% 预算估算，3、4、6 人分别需要 7.8、15.6、39 Mbps 节点出口。若每人只订阅两路等码率的组合流，6 人约需 15.6 Mbps。实际按每个订阅的音轨、视频层、重传和同时房间求和。30% 仅用于示例，不能用接口标称速率替代可用上行。

## 8. 实施顺序与验收

| 阶段 | 主要改动 | 验收重点 |
| --- | --- | --- |
| A · 拨通原生私聊 | 在 `src/frame/msg_center/src/main.rs` 接入通话状态与定向信令，Rust 接口沿用 `MsgCenterClient`、Handler 和分发，联动 `../buckyos-websdk/src/msg_center_client.ts`。Desktop 登录层维护通话，会话标题栏和手机菜单提供入口 | 同 Zone 和跨 Zone 两端通话、正常和强制 TURN、UDP 被禁、同时拨出、多端抢答、离线过期、拒接、切换会话不断线、挂断释放设备 |
| B · 跨 Zone 选点 | 先每 Zone 一个自愿的 OOD，业务状态仍归 msg-center。把本机 3×3 探测移到三个独立 Zone，对照固定发起方、固定群宿主、全员实测三种策略 | 覆盖同 LAN、家庭 NAT、蜂窝、IPv6、仅经 SN 访问和限制 UDP 的网络。验证定向权限、候选超时、节点下线、旧任期重放和重连。记录选点耗时及收益 |
| C · 小群语音和视频 | 在可达且允许的 OOD 上部署媒体进程。新增服务时检查 `src/Cargo.toml`、`src/bucky_project.yaml`、rootfs、scheduler 和网关策略。沿用群宿主的授权与变更通知 | 3–4 人同时说话和开视频，测试新成员、移除、禁言、网络切换、出口拥塞、协调节点掉线、SFU 故障和仅能听的终端。验证不生成录音资产 |
| D · 移动端 | BuckyOSApp 按可信来源和用户操作申请麦克风及相机，接入系统后台来电 | iOS 和 Android 真机测试蓝牙、听筒、前后台、锁屏、进程退出、来电抢占与权限拒绝 |

前端在安全上下文中按用户操作请求采集，摄像头不可用时允许语音接听。结束或注销时关闭通话和设备，不让切换聊天视图影响正在进行的媒体。[W3C 媒体采集规范](https://www.w3.org/TR/mediacapture-streams/)

**上线判断。** 分网络类型统计发起到响铃、接听到首个音频包和首个解码视频帧的 p50/p95、全员接通率、最慢端 RTT、丢包、冻结时长、TURN 占比和出口峰值。用相同的参会者与网络对照固定宿主。若双人选点的耗时大于建连收益，保留快速默认协调和故障切换，把主动探测重点放在群媒体。公网 TURN 的承担方与费用、允许解密媒体的节点范围，以及目标群规模，需要在开放跨网群视频前定下来。
