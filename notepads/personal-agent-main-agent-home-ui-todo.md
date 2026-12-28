# Personal Agent 创建流程与 Agent 主页 UI 优化 TODO

2026-12-03 立项，代码基线 `4938aea9e`。同日 owner 批注了 §6 的 Q1–Q6，都已写进正文；其中 Q3、Q5、Q6 改变了原方案（打开 App 要“环境对等”并修 SDK、Agent 只进主人在的群、向导保留通道 UI）。Q5 引出的 Q7（主人退群后 Agent 怎么办）owner 同日裁决：Agent 跟着离开。目前没有待裁决的问题。

本文给后续实施的 CodeAgent 用：先读 §1、§2，再按 §3 的任务做，§4 是顺序和依赖，§5 是测试与验收，§6 是裁决记录。正文写“推荐”的地方是实施建议，可以按实际情况调整，偏离时在 §7 记一笔。

## 1. 目标

### 1.1 owner 原话

2026-12-03：

> 优化 personal agent 的创建流程
>
> - 添加默认 Agent（主 Agent）概念
>   主 Agent 一定是有写权限的，桌面上的 MyAgent 图标指向当前用户的主 Agent。当主 Agent 不存在的时候，图标才会变回 My Agent。创建的第一个 Agent 一定是主 Agent。（用户如果只有 1 个 agent，那么这个 agent 必定是主 agent → 主 Agent 不可以删除）
>   默认允许加入群聊
> - 创建的时候，默认就是不使用 msg-tunnel，现在的 UI 用 skip 的感觉是没设置 message tunnel 就缺了什么。
>
> 优化 agent 的主页 UI
>
> - 界面结构更像社交 profile，头像居中
> - 修改 Settings、打开浏览器、打开会话（最显眼）3 个常见动作作为按钮放一排，work overview 的结构更节约空间。
> - 点打开默认会话的行为，要根据当前在什么环境下决定，常规的桌面窗口下，也应该用窗口模式拉起 messagehub 并定位到特定会话
> - Add workspace、Add runtime 的按钮太明显了，平时不要显示按钮底框
> - 在 profile edit 界面可以管理配 msg-tunnel

### 1.2 对原话的理解（owner 的裁决见 §6）

1. **“主 Agent”就是已有的 `user.main_agent`**（[spider-garden-split-todo.md](spider-garden-split-todo.md) K14/OG1 引入，HomeStation Goal 跟着它）。不新造概念，在它上面加三条规则：必须读写、不可删除、桌面图标跟随它。
2. **“主 Agent 一定有写权限”** 是硬约束：只读 Agent 不能成为主 Agent（缺省规则跳过它，不能被显式选中），主 Agent 也不能改成只读。推论：用户还没有主 Agent 时创建的 Agent 必须是读写的。
3. **“创建的第一个 Agent 一定是主 Agent”** 现有缺省规则（最早创建、未删除、未失败的那个）已经满足，不需要在创建时显式写 `users/<id>/main_agent`。加了第 2 条后，缺省规则改为“最早创建的**读写** Agent”。
4. **“主 Agent 不可以删除”**：要删就先把另一个 Agent 设为主 Agent。只有一个 Agent 时它就删不掉，想“删掉重建”的流程是：先建一个新的、设为主 Agent、再删旧的（owner 已确认，Q1）。取消正在进行的创建、清理创建失败的记录不算“删除”，照常允许（失败的记录本来就不算主 Agent）。
7. **不处理旧数据**（owner 已确认，Q2）：这是 breaking change，不做迁移，也不为已有 Zone 里不满足新规则的数据（例如显式选了只读 Agent 作主 Agent）写兼容判断。
8. **打开另一个 App 要“环境对等”**（owner 已确认，Q3）：当前页面在窗口里，打开的 App 也在窗口里；当前是独立的全页，打开的也是独立的全页（MessageHub 就是 `/messagehub?…`），不把用户带回整个桌面。这条原则也用来检查 SDK 的 `openApp`（§3.F）。
9. **Agent 只能加入主人也在的群**（owner 已确认，Q5）：比 PRD §5.4 现有规则更严。主人邀请照旧自动接受；别人邀请时，主人不在这个群里就直接拒绝，主人在的话照旧请主人确认。
5. **向导保留 msg-tunnel 的 UI，“不使用外部通道”是默认选中的正常选项**（owner 已确认，Q6），不是一个要“跳过”的缺口：去掉“跳过”“可跳过”“暂不添加”这类说法和跳过按钮，默认选中“只用 Message Center”，直接下一步。创建后也能在 Agent 主页的“编辑资料”里添加、更换、解除。
6. **“Agent 的主页”是 OpenDAN WebUI 的首页**（[Home.tsx](../src/frame/opendan/web/src/pages/Home.tsx)），即桌面上点主 Agent 图标打开的那个窗口（构造 App 的 Web 入口）。没有 Web 入口时 `openAgentHome` 退回“用户与 Agent”详情页，那一页本期只改删除和设为主 Agent 的规则（§3.D），不改版式。

## 2. 现状（按 `4938aea9e` 核对）

| 需求 | 现在的样子 | 位置 |
| --- | --- | --- |
| 主 Agent 存储与缺省 | `users/<id>/main_agent` 存显式选择；没有或失效时取 `created_at` 最早、状态不是 Removed/Failed 的 Agent。**不看权限模式** | [main_agent.rs:44](../src/frame/control_panel/src/main_agent.rs#L44) |
| 设为主 Agent | `user.main_agent.set` 只校验是这个用户的 Agent，只读也能选 | [main_agent.rs:59](../src/frame/control_panel/src/main_agent.rs#L59) |
| 改权限模式 | `agent.update {permission_mode}` 任意 Agent 都能改成只读（Ready 且没有在跑的任务时） | [agent_mgr.rs:3800](../src/frame/control_panel/src/agent_mgr.rs#L3800) |
| 删除 | `agent.delete` 没有任何主 Agent 判断 | [agent_mgr.rs:3954](../src/frame/control_panel/src/agent_mgr.rs#L3954) |
| 群聊缺省 | 向导草稿 `allowGroup: false`；`agent.create` 参数缺省 `allow_group=false`；PRD §3.2 写的也是“关闭” | [model.ts:268](../src/frame/desktop/src/app/agent-setup/model.ts#L268)、[agent_mgr.rs:1419](../src/frame/control_panel/src/agent_mgr.rs#L1419)、[PRD §3.2](../product/users_and_agents/BuckyOS%20Agent的初始化流程PRD.md) |
| Agent 入群 | msg-center 只看 `allow_group`：关着就拒绝；开着时主人邀请自动接受，别人邀请转给主人确认。**不检查主人在不在这个群里**。入群的入口有：邀请（`member_consent`）、Agent 自己创建或加入（`JOIN_METHODS` 的检查）、跨 Zone 的群（`group_remote.rs` 三处） | [group_service.rs:872](../src/frame/msg_center/src/group_service.rs#L872)、[group_service.rs:689](../src/frame/msg_center/src/group_service.rs#L689)、[group_remote.rs:410](../src/frame/msg_center/src/group_remote.rs#L410) |
| 向导的通道步骤 | 第三步“绑定外部消息通道（可跳过）”，底部按钮“暂不添加，使用 Message Center”（`agent-setup-skip-channel`）；状态页还有“跳过通道完成” | [AgentSetupWizard.tsx:58](../src/frame/desktop/src/app/agent-setup/AgentSetupWizard.tsx#L58)、[AgentSetupWizard.tsx:444](../src/frame/desktop/src/app/agent-setup/AgentSetupWizard.tsx#L444)、[ChannelPage.tsx](../src/frame/desktop/src/app/agent-setup/ChannelPage.tsx)、[i18n/agent-setup.ts](../src/frame/desktop/src/i18n/agent-setup.ts) |
| 桌面 My Agent 图标 | 跟随“从桌面引导创建的那个 Agent”（`settings.desktop_entry == 'jarvis_guide'`），**不是**主 Agent。从“用户与 Agent”建的 Agent 不会让图标变化 | [model.ts:43](../src/frame/desktop/src/app/agent-setup/model.ts#L43)、[guide.ts](../src/frame/desktop/src/app/agent-setup/guide.ts) |
| 详情页的主 Agent | 有“主 Agent”徽标、说明卡片和“设为主 Agent”按钮；删除按钮对主 Agent 也可用；通道卡片只读 | [AgentDetailPage.tsx:202](../src/frame/desktop/src/app/users-agents/components/detail/AgentDetailPage.tsx#L202)、[AgentDetailPage.tsx:331](../src/frame/desktop/src/app/users-agents/components/detail/AgentDetailPage.tsx#L331) |
| 主页版式 | 两栏。左栏第一张 `AgentCard`：头像在左、名字和简介在右，下面是 DID、“设置”、“浏览器”三行列表；然后 Overview、Memory、Goals、Skills、Workspaces、Runtimes。右栏是会话列表，“打开默认会话”是会话卡片里的通栏按钮 | [Home.tsx:181](../src/frame/opendan/web/src/pages/Home.tsx#L181)、[Home.tsx:500](../src/frame/opendan/web/src/pages/Home.tsx#L500)、[Home.tsx:551](../src/frame/opendan/web/src/pages/Home.tsx#L551) |
| Work overview | 4 个带底色的大数字方块 + 前 3 个模型的用量表（近 1 小时 / 24 小时 / 全部） | [Home.tsx:304](../src/frame/opendan/web/src/pages/Home.tsx#L304) |
| 打开会话 | `<a href="${desktop_url}/messagehub?…" target="_top">`：在桌面窗口里会把**整个桌面页**导航成全页 MessageHub，丢掉桌面。“浏览器”（`/?agent_browser=`）、“打开 Agent Runtimes”（`/?settings=`）也是 `_top` 整页跳转 | [lib.ts](../src/frame/opendan/web/src/lib.ts)（`messageHubHref`）、[runtimes.ts:7](../src/frame/opendan/web/src/runtimes.ts#L7)（`outerTarget`） |
| 已有的开窗通道 | WebUI 已经通过 `startAppFrame()` 拿到 `AppFrameClient`（选文件在用）。websdk 的 `openApp()` 在桌面里发 `app.open`，桌面 `openAppRequest` 开窗或复用已开的窗口；在独立标签页里新开 `/?open-app=…` 标签。MessageHub 的 launch 支持 `entityId` / `sessionId` / `ownerDid` / `mode` | [pickFile.ts](../src/frame/opendan/web/src/pickFile.ts)、websdk `app-frame.ts:937`、[WebAppFramePanel.tsx](../src/frame/desktop/src/app/web-frame/WebAppFramePanel.tsx)（`onAppOpen`）、[openApp.ts](../src/frame/desktop/src/app/openApp.ts)、[launchPath.ts:146](../src/frame/desktop/src/app/launchPath.ts#L146)、[messagehub/launch.ts](../src/frame/desktop/src/app/messagehub/launch.ts) |
| SDK 在独立标签页里打开 App（不对等） | `AppFrameClient.openApp()` 没有宿主 init 时新开 `systemOpenAppUrl` 即 `/?open-app=<app>&path=…`，加载的是**整个桌面**再开窗口。Desktop 自己的独立页面已经是对等的：系统 App 有独立地址（`systemAppAddress`：`/messagehub?…`、`/app/<id>/…`），`/app/<id>` 会转到这个 App 自己的路由；独立页面里打开别的 App 用 `openStandaloneWindow`，在按窗口 id 命名的标签页里开对方的独立地址。没有独立页面的 App 访问 `/app/<id>` 时直接回 `/`，请求丢了。`openContent()` 的独立标签页回退（`/?open=…`）也是回到整个桌面 | websdk `src/app-frame.ts:937`、`src/open_app.ts:159`、`tests/app_frame_native.test.ts:259`；[address.ts](../src/frame/desktop/src/app/standalone/address.ts)、[StandaloneAppRoute.tsx](../src/frame/desktop/src/app/standalone/StandaloneAppRoute.tsx)、[host.ts](../src/frame/desktop/src/app/standalone/host.ts) |
| Add workspace / Add runtime | `tap border border-line text-xs`，带边框、44px 高的按钮，和卡片标题并排很抢眼 | [Workspaces.tsx:342](../src/frame/opendan/web/src/pages/Workspaces.tsx#L342)、[Runtimes.tsx:137](../src/frame/opendan/web/src/pages/Runtimes.tsx#L137) |
| 编辑资料 | `ProfileDialog` 只有头像、名字、简介，走 OpenDAN 的 `agent.profile_set` | [Home.tsx:69](../src/frame/opendan/web/src/pages/Home.tsx#L69)、[home.rs:160](../src/frame/opendan/src/home.rs#L160) |
| 通道的后端 | control-panel 已有 `agent.set_msg_tunnel {agent_id, platform:'telegram', bot_token}`（会向 Telegram 校验 bot，要求主人资料里已有 Telegram 身份，否则 `owner_identity_missing`）和 `agent.remove_msg_tunnel`。**Desktop 里没有调用方**。`agent.get` 的 `msg_tunnels` 不返回 token。注意：创建后再绑定不会更新 install record 的 `tunnel_state`，详情页显示的状态会停在 `none`/`skipped` | [agent_mgr.rs:3977](../src/frame/control_panel/src/agent_mgr.rs#L3977)、[agent_mgr.rs:4040](../src/frame/control_panel/src/agent_mgr.rs#L4040)、[agent_mgr.rs:2543](../src/frame/control_panel/src/agent_mgr.rs#L2543) |
| 通道调用的权限（缺陷） | `agent.set_msg_tunnel` 用 `locate_agent` 只校验“调用方的 owner 是这个 Agent 的 owner”，所以一个读写 Agent 拿自己的 App 令牌就能改**同一主人其他 Agent** 的通道 | [agent_mgr.rs:2627](../src/frame/control_panel/src/agent_mgr.rs#L2627) |

## 3. 任务

### A. 主 Agent 规则（control-panel，后端先行）

- [x] **A1 主 Agent 必须读写。**
  - `main_agent_of`：缺省取最早创建的**读写** Agent（`created_at`，同时按 `agent_id`）。新数据里也会遇到最早的那个是只读的：A 是第一个 Agent，B 被设为主 Agent 后 A 可以改成只读，之后 `user.main_agent.set {agent_id: null}` 回到缺省时必须跳过 A。权限模式在 spec 里：`agent_spec_key` 的 `AgentSpec`，还没写 spec 的取 `record.pending_spec`（和 `status_view` 的取法一致，见 [agent_mgr.rs:3148](../src/frame/control_panel/src/agent_mgr.rs#L3148)）。都没有就返回空。显式选择不用再查权限：下面两条保证它不会指向只读 Agent，旧数据不管（§1.2 第 7 条）。
  - `set_main_agent`：目标是只读 Agent 时拒绝，错误码 `main_agent_read_only`。
  - `agent.update {permission_mode: read_only}`：目标是当前主 Agent 时拒绝，`main_agent_read_only`，提示先把别的 Agent 设为主 Agent。
  - `agent.create`：调用时这个用户没有主 Agent（`main_agent_of` 为空），新 Agent 就会成为主 Agent，`permission_mode` 必须是 `read_write`，否则 `main_agent_read_only`。并发创建的竞争可以接受，不加锁。
- [x] **A2 主 Agent 不可删除。** `agent.delete` 的目标是 `main_agent_of(owner)` 时拒绝，错误码 `main_agent_undeletable`（管理员删别人的主 Agent 也一样）。不受影响的路径：`agent.create.cancel`、Failed 记录的清理、删除整个用户时连带删 Agent。实施时逐个确认这三条路径不经过 `handle_agent_delete` 的新判断。
- [x] **A3 默认允许加入群聊。** `agent.create` 参数缺省改为 `flag("allow_group", true)`。不改 `AgentSettings::default()`（[app_schema.rs:624](../src/kernel/buckyos-api/src/app_schema.rs#L624)），它影响旧记录的反序列化；要改先确认所有已存的 settings 都带这个字段。
- [x] **A4 收紧通道调用方。** `agent.set_msg_tunnel` / `agent.remove_msg_tunnel` 的调用方是 Agent App 时，只能改它自己（`agent_id` 等于令牌里的 Agent）；用户本人和管理员不变。这是 §3.E6 的前提。
- [x] **A5 绑定后更新状态。** 创建后的 `agent.set_msg_tunnel` 成功时把 install record 的 `tunnel_state` 置为 `Bound`；`agent.remove_msg_tunnel` 去掉最后一个通道时置为 `None`。这样详情页和主页看到的状态是真的。
- [x] **A6 文档。** 更新 [Control_Panel_Service.md](../doc/control_panel/Control_Panel_Service.md) 中 `user.main_agent.*` 那一行（读写约束、不可删除）和 `agent.create` 的 `allow_group` 缺省；新增两个错误码。
- [x] **A7 单测。** `main_agent.rs` 的测试补：只读 Agent 被缺省规则跳过（包括 `set(null)` 回到缺省时）、显式选择只读被拒；`agent_mgr.rs` 补：删除主 Agent 被拒、删除非主 Agent 正常、取消首个 Agent 的创建正常、主 Agent 改只读被拒、无主 Agent 时创建只读被拒、`allow_group` 缺省为真（现有 [agent_mgr.rs:4658](../src/frame/control_panel/src/agent_mgr.rs#L4658) 附近的测试显式传了 `allow_group`，补一个不传的）。

### B. 创建向导（Desktop `app/agent-setup`）

- [x] **B1 通道步骤：不使用是默认，不是“跳过”**（Q6）。保留通道这一步、`ChannelPage.tsx`、草稿的 `channel` 字段和 `buildAgentCreateRequest` 发 `msg_tunnel` 的逻辑，改的是呈现：
  - 选项改为两张 `OptionCard`：第一张“只用 Message Center”（`channel: 'none'`，默认选中，说明“在 Message Center 里和 Agent 对话，不需要额外设置”），第二张 Telegram（现在的卡片）。主人资料里没有 Telegram 身份时 Telegram 卡片照旧不可选，“只用 Message Center”保持选中。
  - 底部按钮只有“上一步 / 下一步”：删掉 `agent-setup-skip-channel` 按钮和 `agentSetup.channel.skip` 文案。
  - 标题和说明去掉“（可跳过）”“(optional)”“不添加也可以……”这类让人觉得不设置就缺了什么的话。推荐标题“消息通道”，说明“Agent 默认在 Message Center 里使用。也可以再接一个外部通道，在 Telegram 等应用里用同一个 Agent；以后可以在 Agent 主页的‘编辑资料’里随时添加或修改。”
  - 其他带“跳过”的文案一起改：`identityMissingBody`（“或跳过此步骤”→“或先只用 Message Center”）、`submitError.owner_identity_missing`、状态页的 `status.skipped` / `status.tunnel.skipped`（“已跳过”→“未绑定”）和 `status.skipTunnel`（“跳过通道完成”→“不绑定通道，完成创建”）。中英文都改，`i18n/agent-setup.ts` 里有其他语言的也一起改。
  - 确认页的通道一行写成“Message Center”或“Telegram”，不出现“无”“未设置”。
  - 后端 `agent.create` 的 `msg_tunnel` 参数保留（Q6）。
- [x] **B2 主 Agent 的权限页。** 向导打开时读 `user.main_agent.get`。这个用户还没有主 Agent 时：权限页固定为读写，只读选项禁用并说明“这是你的第一个 Agent，会成为主 Agent；主 Agent 必须能读写”；`buildAgentCreateRequest` 强制 `read_write`。读不到主 Agent（网络错误）时不锁，交给后端 A1 兜底，错误映射见 B4。
- [x] **B3 群聊缺省打开。** `newAgentSetupDraft` 的 `allowGroup` 改为 `true`。勾选框和说明文案不变（“允许加入群聊不等于允许其他成员使用”这句要留着）。
- [x] **B4 错误映射。** `classifyAgentError` 加 `main_agent_read_only`、`main_agent_undeletable`，配中英文案。
- [x] **B5 主 Agent 提示。** 没有主 Agent 时，在确认页显示一行“这个 Agent 会成为你的主 Agent，桌面上的 My Agent 图标会打开它”。
- [x] **B6 PRD。** 改 [初始化流程 PRD](../product/users_and_agents/BuckyOS%20Agent的初始化流程PRD.md)：§3.2 群聊缺省改为“打开”（理由：Owner-only 的触发规则 §5.5 不变，而且 Agent 只进主人在的群）；§5.4 加“Agent 只能加入主人也在的群”和主人退群时的处理（§3.G）；§4.1 流程图和 §7 去掉“可跳过”，改为“默认只用 Message Center，可选接 Telegram，创建后也能在 Agent 主页的编辑资料里改”；§9 改为“图标跟随主 Agent”；新增一小节写主 Agent 的三条规则。

### C. 桌面 My Agent 图标（Desktop `agent-setup/guide.ts`）

- [x] **C1 图标跟随主 Agent。** `AgentGuideController.load()` 同时读 `agent.list` 和 `user.main_agent.get`（复用 [users-agents/datamodel/api.ts:92](../src/frame/desktop/src/app/users-agents/datamodel/api.ts#L92) 的 `fetchMainAgent`）。`computeAgentGuideState` 改为以主 Agent 为准：

  | 主 Agent | 图标 | 点击 |
  | --- | --- | --- |
  | 有，Ready | 主 Agent 的名字和头像 | `openAgentHome(主 Agent)` |
  | 有，Provisioning / Bound | My Agent + busy 徽标 | 打开向导的创建状态（`openAgentSetup({ source, agent_id })`） |
  | 没有，但用户最近一次创建失败了 | My Agent + error 徽标 | 打开向导，带这个失败 Agent 的 `agent_id`，让用户重试或取消 |
  | 没有 | My Agent | 新向导（`source: 'jarvis_guide'`） |

  - 不再按 `settings.desktop_entry == 'jarvis_guide'` 过滤；`desktop_entry` 继续写（向导的默认名 jarvis 等仍用它区分来源）。
  - “最近一次失败”取这个用户 `install.state == 'failed'` 中 `created_at` 最新的，不限来源。
  - 确认从“用户与 Agent”创建的 Agent 也能用 `openAgentSetup({ agent_id })` 正常显示状态页；不行就补。
  - 读主 Agent 失败时保留上一次的显示，和现在读 `agent.list` 失败的做法一样。
- [x] **C2 主 Agent 变了要刷新。** users-agents 的 `store.setMainAgent` 成功后发 `notifyAgentsChanged`（[agent-setup/events.ts](../src/frame/desktop/src/app/agent-setup/events.ts)），让图标立即跟上，而不是等 30 秒轮询。
- [x] **C3 Mock。** control-panel mock 没有 `user.main_agent.*`（[users-agents/mock/mainAgent.ts](../src/frame/desktop/src/app/users-agents/mock/mainAgent.ts) 自己存）。在 [control_panel_mock.ts](../src/frame/desktop/src/api/control_panel_mock.ts) 里实现 `user.main_agent.get|set`，规则与 A1 一致，users-agents 的 mock 改用它；mock 的 `agent.delete` / `agent.update` / `agent.create` 同步 A1、A2、A3 的拒绝规则和缺省。

### D. “用户与 Agent”详情页

- [x] **D1 删除按钮。** 主 Agent 的删除按钮禁用，旁边写原因和做法（流程 owner 已确认，Q1）：有其他读写 Agent 时“主 Agent 不能删除。先把另一个 Agent 设为主 Agent，再删除这个”；没有时“主 Agent 不能删除。要换掉它，先创建一个新的 Agent 并设为主 Agent，再删除这个”，并给一个“创建 Agent”的入口。后端拒绝时（并发改了主 Agent）显示 B4 的文案。
- [x] **D2 设为主 Agent。** 只读 Agent 不显示“设为主 Agent”，主 Agent 卡片里说明“只读 Agent 不能成为主 Agent”。主 Agent 的权限模式编辑（如果详情页或 Agent 设置页有这个入口）把只读禁用并说明原因。

### E. Agent 主页（OpenDAN WebUI `opendan/web`）

改动集中在 [Home.tsx](../src/frame/opendan/web/src/pages/Home.tsx)。保留现有 `data-testid`（`agent-card`、`agent-did`、`open-agent-browser`、`open-default-session`、`work-overview`、`stat-*`、`model-usage`、`model-row`、`runtime-add`、`workspace-add`），测试跟着改断言即可。手机宽度是主要场景，桌面宽度不能退化。

- [x] **E1 社交 profile 式的头部。** `AgentCard` 改成通栏卡片放在最上面（两栏布局之上）：
  - 头像居中，放大到 96px 左右（手机 80px），下面依次是名字、简介（居中，最多 3 行）、DID（小号等宽字体的可复制胶囊，保持现在的复制行为）。
  - “编辑”是卡片右上角的图标按钮，仅 `profile.editable` 时显示。
  - 原来的“设置”“浏览器”两行列表去掉，由 E2 的按钮代替。
  - 本期不加“主 Agent”徽标（§6 Q4）。
- [x] **E2 三个动作按钮一排。** 头部下面一排三个按钮：**打开会话**（主按钮，accent 实底，最宽，例如 `flex-[2]`）、浏览器、设置（次按钮，浅底或描边）。
  - “打开会话”就是原来会话卡片里的“打开默认会话”（`data-testid="open-default-session"` 移到这里），会话卡片里的那个通栏按钮删掉。
  - “浏览器”只在有 `desktop_url` 时显示（现在的条件）；没有时两个按钮平分。
  - “设置”指向 `#/agent`。
  - 手机上三个按钮也在一行，文字过长时只留图标加 `aria-label`，不换行。
- [x] **E3 Work overview 省空间。**
  - 四个数字改成一行紧凑的统计：数字和标签同一行或上下两行小字，不要底色方块；数字为 0 的项弱化显示。
  - 模型用量默认只显示一行摘要（用量最多的模型和它的“全部”用量），用 `<details>` 展开成现在的三行表。“统计自 …”那行放进展开后的内容里。
  - 目标：收起时整张卡片高度不超过现在的一半。
- [x] **E4 “打开会话”按环境决定去处。** 统一写一个 `openInSystem(app, path, fallbackHref)`，用现有的 `startAppFrame()` 拿 `AppFrameClient`，调 `openApp({ app, path })`。链接保留 `href`（中键、新标签页仍然能用），只拦截普通左键点击，和 Desktop 的 `openAppLink` 一个做法。

  | 环境 | 判断 | 行为 |
  | --- | --- | --- |
  | 桌面窗口（桌面和手机两种 form factor） | `AppFrameClient` 有 init 且 `shellCapabilities` 含 `app.open` | `openApp({ app: 'messagehub', path })`：桌面开出或复用 MessageHub 窗口，并定位到会话 |
  | BuckyOS 客户端（Tauri 容器） | 同上，宿主提供 init | 同上，由宿主决定窗口 |
  | 独立标签页 | 没有 init，但有 `systemOrigin` | 环境对等（Q3）：新开全页 `/messagehub?…`，不回整个桌面。靠 §3.F 修好 SDK 后 `openApp()` 自然得到这个结果，WebUI 不单独处理 |
  | 不在 Zone 里（没有 `desktop_url`） | `startAppFrame()` 返回 null | 维持现状：打开最近的 UI 会话详情 `#/session/<sid>` |
  | `openApp` 返回 `ok:false` | — | 退回 `href` 的原有行为，并在 `ErrorBox` 提示 |

  - `path` 由 `messageHubHref` 的参数生成（`entityId`、`sessionId`、`ownerDid`、`mode=observe`）。先对照 [launchPath.ts:146](../src/frame/desktop/src/app/launchPath.ts#L146) 和 [system-apps.test.ts](../src/frame/desktop/tests/datamodel/system-apps.test.ts) 确认 `app.open` 的 `path` 该写 `/?…` 还是 `/messagehub?…`，不要猜。
  - 会话列表里每一行通往 MessageHub 的链接（`SessionRow`）用同一个函数。
  - 同一机制顺手修掉另两处整页跳转：“浏览器”改为 `openApp({ app: 'agent-browser', path })`（`path` 按 [agent-browser/launch.ts](../src/frame/desktop/src/app/agent-browser/launch.ts) 的 `agentBrowserLaunchQuery`），AddRuntime 对话框里的“打开 Agent Runtimes”改为打开 Settings 的 agent-runtimes 页。去掉 `outerTarget` 的这些用法。
  - 要在真桌面上确认：MessageHub 窗口已经开着时，再点“打开会话”会聚焦这个窗口**并切到目标会话**；不行就在 Desktop 侧让已开窗口接受新的 launch。
- [x] **E5 Add workspace / Add runtime 不要底框。** 改成文字按钮：accent 文字加 `Plus` 图标，平时无边框、无底色，hover / focus-visible 时才出现浅底；保留 44px 的点击高度。Workspaces 页顶栏（`HomeShell extra`）里的 Add workspace 用同一个样式。推荐在 `index.css` 加一个 `.tap-ghost`，不要每处手写。
- [x] **E6 编辑资料里管理消息通道。**
  - UI：`ProfileDialog` 在简介下面加“消息通道”一节，目前只有 Telegram 一行：
    - 未绑定：说明一句用途和“绑定”按钮；点开后输入 bot token（密码框，格式校验复用 `TELEGRAM_BOT_TOKEN_PATTERN`，说明从 BotFather 获取）。
    - 已绑定：显示 `@bot_account_id` 和状态，提供“更换”“解除绑定”（解除要二次确认）。
    - 主人资料里没有 Telegram 身份：说明为什么需要（系统要知道哪些 Telegram 消息来自你），给“去添加”（用 E4 的函数打开 Desktop“用户与 Agent”自己的资料页）和“重新检查”。
    - 通道操作立即生效、有自己的进行中状态和错误，不跟资料的“保存”按钮绑在一起（绑定要连 Telegram 校验，可能失败）。
  - 后端（推荐方案）：OpenDAN 服务加 `agent.msg_tunnel`（读：平台、`bot_account_id`、状态，加上主人有没有 Telegram 身份）、`agent.msg_tunnel_set {platform, bot_token}`、`agent.msg_tunnel_remove {platform}`。调用方限制与 `agent.profile_set` 一致（只有主人），服务用自己的 control-panel 客户端转发到 `agent.get` / `agent.set_msg_tunnel` / `agent.remove_msg_tunnel`，写法参照 [home.rs](../src/frame/opendan/src/home.rs) 的 `enable_through_control_panel`。依赖 A4、A5。
    - 先确认只读 Agent 的主人能不能这样改：只读 Agent 的令牌会被 control-panel `require_agent_permission` 挡住写操作，`agent.profile_set` 是不是有同样的问题要一起看。挡住的话，只读 Agent 的通道管理改走 Desktop 详情页（D 节加一个绑定入口）或由 WebUI 用主人的会话直接调 control-panel，二选一，在 §7 记下选择。
    - bot token 只进不出：读接口和日志都不能带 token。
  - WebUI 的 mock（`model/mock.ts`）补这三个方法；i18n 中英文案从 Desktop 的 `agentSetup.channel.*` 改写过来，其他语言按 WebUI 现有做法补。

### F. SDK：独立标签页里打开 App 要环境对等（websdk 仓库）

owner 要求顺便检查 SDK（Q3）。结论：桌面窗口里没问题（交给宿主开窗）；独立标签页里不对等，要改。websdk 是同级的 `buckyos-websdk` 仓库（`main` 分支），先在那里改并合入，OpenDAN WebUI 和 Desktop 的构建会拉 `buckyos#main`。

- [x] **F1 `openApp()` 的独立标签页回退。** `AppFrameClient.openApp()` 没有宿主 init 时，不再开 `systemOpenAppUrl`（`/?open-app=…`，整个桌面），改为开目标 App 的独立地址 `${systemOrigin}/app/<app><path>`（Desktop 的 `StandaloneAppRoute` 会把有自己路由的 App 转过去，messagehub 的 `/?entityId=…` 落到 `/messagehub?entityId=…`）。开在哪个标签页照抄 Desktop `standalone/host.ts`：按 `appWindowId(zone, app, window)` 命名，同一个 App 的标签页复用；`mode: 'new'` 开新标签；手机浏览器上没有用户手势时的处理参照 `openSiteTab`。`systemOpenAppUrl` / `parseSystemOpenApp` 保留，Desktop 自己的“在桌面打开”（`StandalonePage` 的 `openOnDesktop`）还在用。
- [x] **F2 没有独立页面的 App。** Desktop `StandaloneAppRoute` 现在对 `hasStandalonePage` 为假的 App 直接 `<Navigate to="/">`，请求丢了。改为：已安装的 Web App（包括别的 Agent 的主页）转到它自己的站点（`host.ts` 的 `webAppAddress`），都不是才退回 `/?open-app=`，让桌面开窗。
- [x] **F3 `openContent()` 同样检查。** 独立标签页回退开的是 `/?open=…`（整个桌面）。有独立的预览页面就改为开它；没有的话在 §7 记下，单独立项，不在本期补页面。
- [x] **F4 测试。** websdk：`tests/app_frame_native.test.ts:259` 现在断言 `/?open-app=files&path=…`，改成独立地址，并补 `mode: 'new'` 和命名标签页复用的用例；`pnpm test`。Desktop：`StandaloneAppRoute` 对已安装 Web App 的转发补一个 e2e。

### G. Agent 只能加入主人也在的群（msg-center）

- [x] **G1 入群检查。** 在 msg-center 给“本 Zone 的 Agent 成为群成员”的每个入口加同一个检查：Agent 的主人必须是这个群的在册成员，否则拒绝，新错误码 `agent_owner_not_member`。入口：
  - 被邀请：`member_consent`（[group_service.rs:872](../src/frame/msg_center/src/group_service.rs#L872)）。主人邀请照旧自动接受；别人邀请，主人不在群里就直接拒绝，在的话照旧转给主人确认。
  - Agent 自己加入：`JOIN_METHODS` 那处的 `require_group_enabled_agent`（[group_service.rs:689](../src/frame/msg_center/src/group_service.rs#L689)），这里已经拿到群状态，可以直接查成员。
  - Agent 建群：初始成员里必须有它的主人，否则拒绝。
  - 跨 Zone 的群：[group_remote.rs](../src/frame/msg_center/src/group_remote.rs) 的 410、478、570 三处。群在别的 Zone 时先看本地拿得到的成员信息（邀请里带的群快照等）能不能判断；判断不了就拒绝，并在 §7 记下怎么判断的。
  - 推荐把检查合进 `require_group_enabled_agent`，或者在它旁边加一个函数，各入口都调它，不要每处手写。
- [x] **G2 主人离开群，Agent 跟着离开（Q7，owner 已确认）。** 主人 `group.leave` 或被 `group.remove_member` 后（[group_service.rs:2408](../src/frame/msg_center/src/group_service.rs#L2408)），他在这个群里的 Agent 在同一个事务里一起离开，并在群里留一条系统消息（例如“<Agent> 随主人离开了群”）。这样“Agent 只在主人也在的群里”一直成立。
- [ ] **G3 Desktop 提示。** MessageHub 邀请 Agent 入群的地方（成员选择、邀请结果）对 `agent_owner_not_member` 给明确文案：“这个 Agent 只能加入它的主人也在的群”。邀请别人的 Agent 时，主人不在群里的那些 Agent 在候选里置灰，并说明原因。
- [x] **G4 测试。** msg-center 单测：主人邀请接受；主人在群里时别人邀请转给主人确认；主人不在群里时别人邀请被拒；Agent 建群不带主人被拒；Agent 自己加入（主人在 / 不在）；主人退群后 Agent 跟着离开。`cargo test -p msg_center`（包名以 `Cargo.toml` 为准）。

## 4. 顺序与依赖

1. A1–A5 + A7（control-panel 规则和测试）、G（msg-center 入群规则）、F1/F2（websdk 与 Desktop 的独立标签页）三块互不依赖，可以并行。
2. B（向导）、C（图标）、D（详情页）依赖 A1–A3 的错误码和缺省；E1–E5（WebUI 版式和开窗）不依赖后端，可以最先做，E4 在独立标签页里的效果要等 F1 合入 websdk。
3. E6 依赖 A4、A5。
4. A6、B6 文档最后对齐实际实现。

## 5. 测试与验收

- control-panel / msg-center：`cargo test -p control_panel -- --test-threads=1`、`cargo test -p msg_center -- --test-threads=1`（在 `src/` 下），A7、G4 的用例全过。
- websdk：F4 的用例，`pnpm test`（在 `buckyos-websdk/` 下）。
- Desktop（`src/frame/desktop/tests/`）：`datamodel/agent-setup.test.ts`（`computeAgentGuideState` 新表格的四行、新草稿 `channel` 为 `none` 且请求不带 `msg_tunnel`、选 Telegram 时带、首个 Agent 强制读写、`allow_group` 缺省）；e2e `e2e/pages/agent-setup.spec.ts`（通道页默认选中“只用 Message Center”、没有跳过按钮、页面上没有“跳过 / 可选”字样、选 Telegram 的路径照旧可用）、`users-agents.spec.ts`（主 Agent 删除禁用、只读不能设为主）、`desktop.spec.ts`（图标跟随主 Agent：从“用户与 Agent”创建也会变；切换主 Agent 后图标立即变）。
- OpenDAN WebUI：`opendan/web/tests/e2e/home.spec.ts` 改断言并补：头部居中、三按钮一排、`open-default-session` 在桌面框架里发 `app.open`（可以在测试里模拟 shell init）、没有宿主 init 的独立标签页里打开的是 `/app/messagehub…`（F1 合入后）、不在 Zone 时退回会话详情、Add 按钮无边框（检查计算样式）、编辑资料里的通道绑定和解除。
- 真机 / DV：在 devtest Zone（`uv run start.py --all`，非 Linux 加 `--edition lite`）里走一遍：新用户从桌面 My Agent 创建 → 权限锁读写、通道页默认“只用 Message Center”直接下一步 → 图标变成 Agent 名字和头像 → 点开主页 → “打开会话”在桌面里开出 MessageHub 窗口并定位到和 Agent 的会话（不是整页跳转）→ 编辑资料绑定 Telegram bot → 详情页显示已绑定 → 再建第二个 Agent，设为主 Agent，图标跟着变 → 删除第一个成功、删除当前主 Agent 被拒 → 把 Agent 拉进一个主人在的群成功；别的用户把它拉进主人不在的群被拒；主人退群后 Agent 跟着离开 → 把 Agent 主页单独开在浏览器标签页里，点“打开会话”新开的是全页 `/messagehub?…`。手机宽度（iOS Safari / Android Chrome）至少看一次主页头部和三按钮。
- 涉及容器内 WebUI 的改动要按 AGENTS.md 重建镜像：`./build_aios --local-test` 后 `uv run src/start.py --skip-update`；host runtime 的 Agent 走宿主机安装的 OpenDAN，`uv run buckyos-build.py` 后 `uv run start.py`。

## 6. 裁决记录

owner 2026-12-03 批注 Q1–Q6，原话照录；Q7 是根据 Q5 新提的，owner 同日裁决。

| # | 问题 | 裁决 | 写进了 |
| --- | --- | --- | --- |
| Q1 | 只有一个 Agent 时它删不掉。用户想“删掉重建”只能先建一个新的、设为主 Agent、再删旧的。可以接受吗？ | “是的，就是这个流程。” | §1.2 第 4 条、A2、D1 |
| Q2 | 已有数据里缺省主 Agent 是只读的（或显式选了只读的）怎么办 | “不用管旧数据。breaking change” | §1.2 第 7 条、A1、A7 |
| Q3 | 独立标签页里点“打开会话”：新开“桌面 + MessageHub 窗口”的标签（SDK 现有行为），还是新开全页 `/messagehub?…` | “结果上是新开全页 `/messagehub?…`，可以顺便看看 SDK 的行为逻辑是否正确。原理就是环境对等，现在在窗口里，那么打开的 messsagehub 也要在窗口里” | §1.2 第 8 条、E4、§3.F |
| Q4 | 主页头部要不要显示“主 Agent”徽标 | “按你的建议”：本期不做 | E1 |
| Q5 | 群聊缺省打开后，主人邀请 Agent 入群会自动接受（PRD §5.4 现有规则）。是否符合预期 | “Agent 只能加入主人也在的群。” | §1.2 第 9 条、§3.G、B6 |
| Q6 | `agent.create` 的 `msg_tunnel` 参数还留不留 | “留。UI 也是要留的，只是不设置是默认情况” | §1.2 第 5 条、B1、E6 |
| Q7 | 主人退出或被移出一个群后，他在这个群里的 Agent 怎么办 | “Yes, Agent leaves”：Agent 跟着离开，并留一条系统消息 | G2 |

## 7. 实施记录

2026-12-03 实施，未提交。A、E、F、G 由并行的子任务完成，B、C、D 和文档在主线完成，最后统一核对、合跑测试和 DV。

### 7.1 改动

**A（control-panel）**
- `main_agent.rs`：缺省主 Agent 取最早创建的读写 Agent（权限模式先看 `agent_spec_key`，没有再看 `pending_spec`）；`set_main_agent` 拒绝只读；新增 `require_writable_main`（`agent.create`、`agent.update {permission_mode}` 调用）和 `require_not_main`。
- `agent_mgr.rs`：`agent.delete` 走新的 `delete_agent`（先查主 Agent 再 `begin_agent_removal`）；`allow_group` 缺省 `true`；两个通道方法加 `require_own_agent_for_app`（A4）和 `record_tunnel_state`（A5）。
- 错误码 `main_agent_read_only`、`main_agent_undeletable`，都是 `reason()` 的 `"<code>: …"` 形式。
- 文档：`doc/control_panel/Control_Panel_Service.md`（顺带改掉“`agent.update` 不提供权限模式切换”这句旧话，代码其实接受）；Jarvis 手册 `buckyos_admin/references/{runtimes,settings}.md`、`opendan_agent_dev/references/deployment.md`。
- A2 三条路径逐个确认过：`agent.create.cancel` 直接调 `begin_agent_removal`，不经过新判断；后端没有 Failed 记录的自动清理，Desktop 状态面板的“放弃”在 tunnel/start 失败时调 `agent.delete`，但 Failed 记录不算主 Agent，所以放行；`user.delete` 只改用户状态，不删 Agent。

**B / C / D（Desktop）**
- `agent-setup/model.ts`：`computeAgentGuideState(agents, userId, mainAgentId)` 按 §3.C1 的表格；`agentSetupSourceOf` 由 `desktop_entry` 推出来源，失败或进行中的创建按它的来源打开状态页；新草稿 `allowGroup: true`；`withMainAgentRule` 在要成为主 Agent 时把权限改成读写，`buildAgentCreateRequest(..., becomesMain)` 用它；错误分类加两个新码。
- `guide.ts`：`load()` 同时读 `agent.list` 和 `user.main_agent.get`，任何一个读不到都保留上一次的显示。
- 向导：`useBecomesMainAgent`（只在 `user.main_agent.get` 成功且为空时为真，`onAgentsChanged` 时重读）；权限页只读选项禁用并说明；通道页第一张卡片“只用 Message Center”，底部只有上一步/下一步；确认页显示“会成为主 Agent”和通道“Message Center / Telegram”；后端返回 `main_agent_read_only` 时回到权限页并重读主 Agent。
- 文案：`i18n/agent-setup.ts`、`users-agents.ts` 和 8 个 `locales/*.json`，按 B1 改掉所有“跳过/可选”，新增 B2、B4、B5、D1、D2 的文案。
- 详情页（`AgentDetailPage.tsx`）：主 Agent 的删除按钮禁用，按有没有其他读写 Agent 显示两种说明，没有时给“创建 Agent”（只对本人且有创建权限时显示）；只读 Agent 不显示“设为主 Agent”并说明原因；`AgentTemplateSettings.tsx` 里主 Agent 的只读选项禁用。
- C2：`store.setMainAgent` 成功后 `notifyAgentsChanged()`。
- C3：删掉 `users-agents/mock/mainAgent.ts`；`control_panel_mock.ts` 实现 `user.main_agent.get|set`，并同步 A1、A2、A3 的拒绝规则和缺省。users-agents 的 store 不再分 mock / 真实两条路。
- PRD：§3.2、新 §3.5（主 Agent 三条规则）、§4.1、§5.4、§6、§7、§8.2、§9、§11.1、§12（AC-11/22/23/32/36/43 改写，新增 AC-49–52）、§13、§14。

**E（OpenDAN WebUI + OpenDAN 服务）**
- `pages/Home.tsx`：E1 通栏居中的 profile 头部（手机 80px、`sm` 起 96px 头像，简介最多 3 行，可复制的 DID 胶囊，`editable` 时右上角铅笔），去掉“设置”“浏览器”两行；E2 一排三个按钮，`open-default-session` 移到这里做主按钮（`flex-[2]`），没有 `desktop_url` 时两个按钮平分；E3 四个数字一行、0 弱化，模型用量收成一行摘要放进 `<details>`；E6 `ProfileDialog` 里的 `ChannelSection`，有自己的进行中状态和错误，不跟资料的保存绑在一起。
- `lib.ts`：`messageHubHref` 换成 `messageHubLink`（返回 `{app, path, href}`）和 `useAppLink()`（只拦普通左键，保留 `href`）；`pickFile.ts` 新增 `openInSystem(app, path, fallbackHref)`。会话按钮、`SessionRow`、浏览器（`agent-browser`，`/?agent=<did>`）、AddRuntime 的“打开 Agent Runtimes”（`settings`，`/agent-runtimes`）、“去添加”（`users-agents`，`/self`）都走它。
- E4 的 `path`：messagehub 写 `/?entityId=…[&sessionId=…][&ownerDid=…&mode=observe]`，依据是 `launchPath.ts` 给 messagehub 拼 `/?${search}`、`system-apps.test.ts` 的 `'/?notify=n1' → '/messagehub?notify=n1'`。参数顺序调成和 MessageHub 上报的一致：MessageHub 窗口已开着时，路径不同就带新的 `launch` 提到前面并切到目标会话（`MessageHubLink` 以 `launch.requestId` 为 key 重新挂载），路径相同只聚焦。Desktop 不用改，`open-app.spec.ts` 新增一条验证。
- `index.css`：`.tap-ghost`（E5，Workspaces、Runtimes 和 Workspaces 顶栏共用）和 `.tap-fit`（放不下时文字掉到隐藏的第二行，只剩图标）。
- 模型：`MsgTunnel` 类型和 `msgTunnel` / `setMsgTunnel` / `removeMsgTunnel`；mock 加 `zone=off`、`tunnel=bound`、`tunnel=no-identity` 场景。i18n：新 key 由 Desktop `agentSetup.channel.*` 改写，8 个语言一起补。
- OpenDAN 服务 `home.rs` / `service.rs`：`agent.msg_tunnel`（读，返回平台、`bot_account_id`、`tunnel_state`、主人有没有 Telegram 身份、`read_only`、`agent_id`）、`agent.msg_tunnel_set {platform, bot_token}`、`agent.msg_tunnel_remove {platform}`，用服务自己的 control-panel 客户端转发；token 不出现在结果、错误和日志里。文档在 `src/frame/opendan/README.md`（home 的 kRPC 方法表在那里，不在 `doc/opendan/`）。

**F（websdk + Desktop standalone）**
- websdk `src/open_app.ts` 新导出 `systemAppUrl(systemOrigin, {app, path})`（`/app/<app><path>`，`/?…` 写成 `/app/<app>?…`）；`src/app-frame.ts` 新增 `openAppTab`，照抄 Desktop `standalone/host.ts`：按 `appWindowId` 命名标签页并复用，`mode: 'new'` 开新标签，没有用户手势或弹窗被拦时当前标签页跳过去。`SDK.md` 同步，`dist/` 重新构建（这个仓库跟踪 dist）。
- Desktop `standalone/host.ts` 新增 `forwardedAppAddress`，`StandaloneAppRoute` 对没有独立页面的 App 渲染 `ForwardedApp`：已安装且有 web host 的 App 转到它自己的站点，否则 `/?open-app=`。
- F3：独立标签页里 `openContent(…, 'preview')` 改为开 `/app/preview?open=…`；`default` 和 `chooser` 仍开 `/?open=…`（整个桌面），因为没有能解析默认 App 或显示选择器的独立页面，需要单独立项。

**G（msg-center + MessageHub）**
- `group_service.rs`：新错误码 `agent_owner_not_member`；`require_agent_owner_member` 在 `allow_group` 检查之上再要求主人是在册成员（`MemberStatus::Active`），接到 `member_consent`、`group.accept_invitation` / `group.request_join`（移到 `groups.begin` 之后，用事务内的群状态）、`create_group`、`approve_member`；`agents_leave_with_owner` 在 `group.leave` 和 `group.remove_member` 的同一事务里让主人的 Agent 离开，记一条 `entity.member_left_with_owner`（actor 是主人，subject 是 Agent）。
- `group_remote.rs`：三处跨 Zone 入口加同一检查。群在别的 Zone 时由 Agent 所在的 Zone 判断：主人在本地有这个群的已加入且未停用的绑定（`joined_group_route(owner, group)`，代码里判断“用户是否参加远端群”用的就是它）才放行，否则拒绝。主办 Zone 不知道别的 Zone 的 Agent 属于谁，邀请通知里也没有成员列表，所以只能这样判断；绑定在同步前可能短暂过时，对 Agent 是偏向拒绝。
- Desktop：`groupModel.ts` 的 `groupFailureText` 覆盖新错误码，建群、邀请结果、邀请卡片、群面板都用它；时间线 `renderers.tsx` 的 `knownActions` 加了新动作；文案 en/zh 和 8 个语言。
- 文档：`doc/message_hub/Self-Host-Groupv2.md`、`Session State and Action Log.md`、`doc/sdk/扩展self-host-group.md`、`messagehub/UI_DATAMODEL.md`。

### 7.2 与本文的偏差

- **A4 范围更大**：所有 App 会话都只能改自己那个 Agent 的通道（令牌 `app:<agent_id>@<owner>` 的 AppId 等于 `agent_id`），不只 Agent App。普通 App 的令牌不对应任何 Agent，所以现在被拒，之前它能改主人所有 Agent 的通道。用户会话（包括 `buckycli`）和管理员不变。拒绝是 `NoPermission`，没有单独的错误码。
- **A5 只对 Ready 的 Agent 生效**：创建过程中仍由通道步骤设置 `tunnel_state`，中途改它会让 bind 步骤跳过通道步骤和 msg-center 的重载。所以在 Failed 的 Agent 上改了通道、之后重试到 Ready，`tunnel_state` 是创建流程留下的值。记录更新的 CAS 重试 3 次后返回 `agent_busy`；这时通道设置已经写进去了，调用却报错。
- **A1 创建检查的位置**：放在幂等检查之后，重放已有的创建请求仍返回已有记录。
- **E**：
  - E6 只读 Agent 的选择：只读 Agent 自己的 App 令牌在 control-panel 是只读的，`require_agent_permission` 挡住 `agent.set_msg_tunnel` / `agent.remove_msg_tunnel`（`agent.get` 放行）。选了“WebUI 用主人的会话直接调 control-panel”：`agent.msg_tunnel` 返回 `read_only` 和 `agent_id`，只读时 WebUI 直接调 `/kapi/control-panel/`，主人会话是 User 身份，不受 Agent 权限模式约束。
  - `agent.msg_tunnel_set` / `_remove` 比 `agent.profile_set` 严：任何 Agent 自己都不能调，读写的也不行（和 `sync.set_secret` 一样，bot token 是凭据）。
  - `openApp` 返回 `ok:false` 时在新标签页打开 `href` 并显示 ErrorBox，而不是当前页跳走，否则 ErrorBox 看不到。
  - 手机上两个次按钮只显示图标；“打开会话”在 390px 放得下文字，更长的翻译在 375px 也可能只剩图标。
  - `Skills.tsx` 的 `skill-waiting-open` 仍用 `outerTarget`，不在 E4 点名的几处之内。
  - `agent.profile_set` 的同一个问题（原有，E6 要求一起看）也修了：只读 Agent 的主人在主页“编辑资料”保存会失败，因为服务用运行时身份写资料，只读运行时的 RBAC 组 `agent_read_only` 只允许 read/list/query/subscribe。现在 `agent.profile` 多返回 `zone_agent_id`（control-panel 的 Agent 标识，`--dev` 为 `null`）和 `read_only`（运行时用 `load_agent_permission_mode` 读自己的 AgentSpec，读不到当作读写）；只读时 WebUI 用主人的会话调 control-panel `agent.profile.set`，再从服务读回资料。读写 Agent 照旧走 `agent.profile_set`。`README.md` 同步。
- **F**：websdk 的改动已推到 `buckyos-websdk` 的 `main`（`17cce5a`）。新标签页（`mode: 'new'`、预览的 `newWindow`）带 `noopener`，Desktop 自己开新标签时不带；命名标签页不带 `noopener`，否则找不回来复用。没有用户手势时当前标签页跳转，所有浏览器都这样，不只手机。F2 在路由里自己读已安装 App 列表（真实环境 `apps.list`，mock 用桌面的 App 列表），不经过桌面 store。新增公开导出 `systemAppUrl`。
- **G**：
  - 只管群成员。会话访客（`accept_session_invitation`、`submit_guest_request`）仍只查 `allow_group`，访客不是群成员。
  - 多了 `approve_member` 的检查，免得主人离开后还在等待审批的 Agent 被批准进群。
  - Agent 建群：初始邀请处理完后主人必须是 Active。本 Zone 的 Agent 和主人互为好友，主人会自动接受，所以通常能过。
  - G2：Agent 是群主时不跟着离开，要先转让群主；系统消息是新动作 `entity.member_left_with_owner`，不复用 `entity.member_left`；主人那些 Agent 还没处理的邀请不撤销，但主人不在群里时它们接受不了、也批不了。
  - G2 不处理主办在别的 Zone 的群：本地没有离开路径，主办 Zone 也不知道 Agent 属于谁。
  - G3 的候选置灰没做（所以 G3 没打勾，错误文案做了）：PeoplePicker / `LookupCandidate` 和 MessageHub mock 都没有 Agent 主人信息，只能在调用失败后提示。
  - 错误码映射放在 `app/messagehub/groupModel.ts`，没有放进共用的 `components/conversation/model/groupNotice.ts`（`knownGroupErrors`），以后可以挪。
- **C**：状态面板按创建来源打开（`agentSetupSourceOf`），从“用户与 Agent”创建的失败记录也能在图标点开后重试或取消。

### 7.3 测试

- `cargo test -p control_panel -- --test-threads=1 --skip rpc_stack_tests`：286 过，1 ignored。不加 `--skip` 时 `rpc_stack_tests::public_login_and_invite_rejection_fit_small_worker_stack` 在 1 MiB 栈上溢出，整个测试进程中止。还原本次改动后同样溢出，是原有问题，需要单独处理。
- `cargo test -p msg_center -- --test-threads=1`：276 过，2 ignored；新增 4 个用例（含跨 Zone 的 `an_agent_accepts_a_remote_group_only_after_its_owner_joined`）。
- websdk：`app_frame_native` + `open_app` 107 过；整体 `pnpm test` 1505 过、24 skipped，`app_frame_transfer.test.ts` 和 `provision_activate.test.ts` 两个套件因 `Array.prototype.at` 在 es2020 lib 下的 TS2550 编译失败，文件未改动，是原有问题。
- OpenDAN WebUI：`pnpm check`、`pnpm lint` 通过；`pnpm exec playwright test` 75 过，新增的 home 用例覆盖头部居中、1280 和 375 宽度下三按钮一排、不在 Zone 时两按钮平分、`<details>` 摘要和手机上概览不超过 160px、四处 `app.open` 请求、`ok:false` 的退回、独立标签页（F1 合入后断言收紧为新标签页落到系统入口的 `/app/messagehub?entityId=…`）、`zone=off` 退回会话详情、Add 按钮的计算样式（0 边框、透明底、不低于 44px）、通道绑定（格式错误、Telegram 拒绝、回车提交）、更换、解除（确认和取消）、没有身份时“去添加”和“重新检查”、不在 Zone 时没有通道一节。
- `cargo test -p opendan -- --test-threads=1`：128 过，3 个失败都在 `browser::`（两个看起来只适用于 Linux 的进程组用例，一个多了 `url` 字段），`browser/` 本次没改。新加的 `home::tests` 和 `service::permission_tests` 全过。
- Desktop `open-app.spec.ts` 6 过（含 E 新加的“已开的 MessageHub 窗口被提到前面并切到目标会话”）。
- Desktop：`tsc -b` 无错；`deno test tests/datamodel/agent-setup.test.ts` 12 过；e2e `standalone-open-app.spec.ts`（新，3 个）、`standalone-apps.spec.ts` 中 agent-guide 那条（改为落到主 Agent 的页面）通过。
- Desktop e2e 里已知的失败，与本次改动无关：
  - MUI 7.3.9 的 `Switch` 传了 `slotProps.input` 就会丢掉默认的 `role="switch"`，所有 `getByRole('switch', …)` 找不到元素。`agent-setup.spec.ts` 3 条、`users-agents.spec.ts` 1 条因此失败；在临时副本里把 switch 换成 checkbox 后 `agent-setup.spec.ts` 21 条全过。
  - `standalone-apps.spec.ts` 的 HomeStation 那条期望根页面的 `second_row` 是 tabs，现在 HomeStation 只有 MyPublications 发 tabs，HomeStation 代码本次没人改。
  - `users-agents.spec.ts` 手机那条最后断言打开 App 后根元素不可滚动，失败；改动的文件都不碰手机首页布局，没有和基线对比。
  - `messagehub-group.test.ts` 的 deno 类型检查因 `SelectDialog.tsx` 的 CSS module 失败（原有依赖链），`--no-check` 10 条全过。

### 7.4 DV（devtest Zone，Lite）

- 部署：`uv run buckyos-build.py --skip-web -s control_panel msg_center` 和 `-s opendan opendan_web`，替换 `/opt/buckyos/bin/{control-panel,msg-center,opendan}` 的可执行文件和 `bin/opendan/web/`，Desktop `npx vite build` 后 rsync 到 `bin/control-panel/web/`，`start.py --skip-update`。Lite 版的 Jarvis 跑在宿主机 runtime 上，用的就是 `bin/opendan`，不用重建镜像。替换前的副本在 `~/buckyos_backup/dv-main-agent-20261203-1723`。重启后 Jarvis 在新的 opendan 上运行，几个服务日志里没有 panic（opendan 启动时那条缺 `/opt/buckyos/instance` 的 ERROR 以前的日志里就有）。websdk 推到 `main` 后，WebUI 的 `node_modules/buckyos` 更新到 `17cce5a`（`pnpm-lock.yaml` 不入库，`package.json` 不变），重建 `opendan_web` 再部署，产物里有新的 `openAppTab`，opendan 自己的端口上 `index.html` 指向新产物（WebUI 由目录直接提供，不用重启）。
- 已验证：devtest 唯一的 Agent（Jarvis，读写，即主 Agent）用 `buckyos agent set … --permission-mode read_only` 改只读，被拒 `main_agent_read_only: … stays read-write: make another Agent the main Agent first`，Agent 仍是读写。
- 只读 Agent 的资料保存：新的 opendan 已部署，Jarvis 正常运行；服务端口要求会话令牌，没有在真 Zone 上读到 `agent.profile` 的新字段，DV Zone 上也没有只读 Agent，所以改走 control-panel 的这条路和通道那条一样，只有类型检查和 mock e2e 覆盖（mock 不经过 krpc 路由）。
- 未验证：§5 的界面走查。内置浏览器面板拦截了 `test.buckyos.io` 的全部静态资源（`net::ERR_BLOCKED_BY_CLIENT`），页面打不开；`buckyos` CLI 没有创建、删除和主 Agent 的命令。所以“新用户从 My Agent 创建 → 图标 → 主页打开会话 → 绑定 Telegram → 第二个 Agent 设为主 → 删除 → 群规则 → 独立标签页”这一串，以及手机宽度的主页，都没在真 Zone 上走过，只有 mock e2e 和单测覆盖。
