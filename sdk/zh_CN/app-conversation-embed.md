# 在应用里嵌入和 Agent 的对话

应用想让用户在自己的页面里和 Agent 对话时，不必自己写聊天界面，可以用 iframe 嵌入 Zone 提供的系统会话页。这篇写给开发网页应用的开发者，讲什么时候适合这样做、最少要写哪些代码、怎么选择要打开的会话、怎么附带内容、系统怎么认定应用的身份、应用能拿到什么和拿不到什么，最后给出协议消息表和一个完整的例子。读者需要先了解[静态网页应用](app-static-web.md)和 [BuckyOS Runtime](runtime.md) 里的登录方式。

## 什么时候用

典型的场景是“和 Agent 讨论这个文档”：用户在编辑器里点一下，旁边出现和自己 Agent（有自己 DID、由系统运行的智能体）的对话，应用把当前文档作为附件发过去，之后用户接着在框里聊。系统自带的文本编辑器 Text Editor 就是这样做的。

嵌入的是 Desktop（浏览器里的 BuckyOS 桌面）提供的页面 `/embed/conversation`，它渲染的是 MessageHub（消息中心）用的同一个会话组件。所以回答 Agent 的提问、停止正在进行的 Turn（会话里的一轮推理）、附件、语音、表情、Markdown 显示这些能力都跟着系统走，应用不用实现，也不用跟着系统升级。

这样做还有一个原因：系统会话页用的是用户在 Zone 根域名下自己的登录会话，令牌不经过应用；系统页也不把消息内容交给应用。应用能观察会话状态，也能按请求号确认自己提交的消息是否受理、对应回合是否结束。

不适合的情况：应用要在后台自动和 Agent 交互、或者要读取对话的内容。目前没有给应用的这类接口，见下文“应用能拿到什么”。

## 最小用法

SDK 的 `buckyos/app-frame` 入口提供 `ConversationEmbed`。它只管一个 iframe：生成 iframe 的地址，完成握手，转发消息。

```ts
import { buckyos } from 'buckyos'
import { ConversationEmbed } from 'buckyos/app-frame'

await buckyos.initBuckyOS('notes.example.bns.did')
const iframe = document.querySelector<HTMLIFrameElement>('#agent')!

const embed = new ConversationEmbed({
  systemOrigin: `${location.protocol}//${buckyos.getZoneHostName()}`,
  frame: () => iframe,
  init: { target: { kind: 'agent' }, theme: 'light', locale: navigator.language, placeholder: '问问这篇笔记' },
  onState: (state) => console.log('state', state.status, state.sessionId, state.error),
  onTurn: (mode) => console.log('turn', mode),
  onError: (code) => console.log('error', code),
})
iframe.allow = 'clipboard-write'  // 在设置 src 之前；让会话页里的“复制”按钮能写剪贴板
iframe.src = embed.url

// 以用户的名义发一条消息；握手完成之前调用会排队，之后按顺序发出
embed.send({ text: '我们来讨论这篇笔记', attachments: [{ kind: 'cyfs-path', path: 'cyfs:///home/alice/notes/plan.md' }] })

embed.update({ theme: 'dark' })   // 主题、语言跟着应用变
// 移除 iframe 时调用 embed.dispose()
```

- `systemOrigin` 是 Zone 根域名，例如 `https://test.buckyos.io`。协议要和应用页面一致，所以用 `location.protocol` 拼。`getZoneHostName()` 要在 `initBuckyOS()` 之后调用。
- `init` 在握手时交给系统页：`target` 决定打开哪个会话（下一节）；`theme` 是 `light` 或 `dark`；`locale` 是语言代码，系统页选一种它支持的语言，没有匹配的就用英文；`placeholder` 是输入框的提示文字，最多 200 个字符。
- `allow="clipboard-write"` 把写剪贴板的权限委派给系统页，要在设置 `src` 之前写上。系统页不读剪贴板，不用委派 `clipboard-read`。没有委派时，系统页改用浏览器的旧接口复制文字；两种都被拒绝时，它会提示用户手动复制。
- 系统页填满 iframe 的高度。在手机上，软键盘弹出时输入框保持在键盘上方。

## 打开哪个会话：`target`

这里的会话指 MessageHub 里用户和 Agent 之间的一段对话，对 Agent 来说就是一个 UI 会话。

| `target` | 打开哪个会话 |
| --- | --- |
| `{ kind: 'agent', agentDid?, memoryMode?, title? }` | 用户和这个 Agent 之间、由本应用建立的最近一个会话。还没有时显示一个空会话，第一条消息（应用的 `send`，或用户在输入框里发的）创建它 |
| `{ kind: 'agent', agentDid?, conversationKey, memoryMode?, title? }` | 按应用内的业务键打开或创建，握手后即可拿到会话 ID |
| `{ kind: 'agent', agentDid?, newSession: true, memoryMode?, title? }` | 每次打开都新建，恢复时请用返回的 ID |
| `{ kind: 'session', sessionId }` | 指定的会话，但只能是本应用建立的；别的会话返回 `denied`，不存在的返回 `not_found` |

`agentDid` 不填时用用户的默认 Agent：用户自己的 Agent 里第一个已经装好、可以使用的。用户一个 Agent 都没有时返回 `not_found`。填了 `agentDid` 时，系统页只检查它是不是 DID 格式，不检查它是不是这个用户的 Agent，所以通常不填。

### 同一局棋如何在别的标签页恢复

用稳定的 `conversationKey`，例如 `game/42`。用户、应用或 Agent 不同，即使业务键相同也各用各的会话。同一范围内，同键并发打开共用一个会话。换键后从空会话开始。要跨设备或在默认 Agent 改变后恢复，请保存并重用原来的 `agentDid`，或者直接用 `sessionId`。每次重开都用 `newSession: true` 会再建一条，不能与业务键同用。

`onState` 在会话确定后返回 `{status: 'ready', sessionId, created}`。首次创建时 `created` 为真。标题 `title` 最多 64 个字符，只在新建时写入，重开不会覆盖用户改过的标题。业务键去掉首尾空白后为 1 到 128 个字符，键和标题都不能含控制字符。

`memoryMode` 决定这段对话和由它发起的工作能否读写长期记忆。它不清空会话历史。

| 取值 | 含义 |
| --- | --- |
| `normal` | 读写长期记忆 |
| `no_write` | 可读，不写 |
| `no_read_write` | 不读也不写 |

新建默认用 `normal`。按键恢复时，省略模式会沿用已有模式，显式指定不同模式会返回 `memory_mode_conflict`。如果未指定业务键也未要求新建，仍选择本应用最近活跃的匹配会话，指定模式时仅匹配该模式。没有匹配时先收到不含 ID 的 `ready`，等第一条消息才创建会话。

这些会话就是用户和 Agent 之间的普通会话，保存在用户自己的消息中心里，用户在 MessageHub 里也能看到它们。

## 发消息和附件

`send({ text, attachments })` 以用户的名义发出一条消息，消息出现在会话里，用户看得到。

- `text` 最长 65536 个字符，`attachments` 最多 32 个，超出时系统页返回 `invalid_params`。`text` 为空、又没有附件的消息被忽略。
- 系统页还没确定会话时（握手刚完成、还在加载），消息排队，就绪后按顺序发出。目标出错（例如 `not_found`）时，排队的消息不会发出。
- 发送失败时，应用收到 `denied` 错误。

附件是 Zone 内容的引用（`TransferableContentRef`），两种写法的处理不同：

| 附件 | 怎么发 |
| --- | --- |
| `{ kind: 'object-id', objectId }` | 作为消息的附件发出，引用一个命名对象（用内容哈希标识的不可变对象） |
| `{ kind: 'cyfs-path', path }` | 路径不指向具体的对象，系统页把它作为一行文字附在消息正文后面，例如 `cyfs:///home/alice/notes/plan.md`。Agent 用自己的权限去读这个路径 |

所以用 `cyfs-path` 时，要读到文件的是 Agent，不是应用：应用自己能读这个文件，并不代表 Agent 也能读。

## 确认一条消息有没有受理

例如一局棋用一个业务键，每一步用一个请求号。应用先持久保存请求号和这一步的内容，再发送。两个标签页必须用同一个目标会话和同一个请求号。只选最近活跃会话时，并发首次打开可能各自创建会话。

```ts
import { buckyos } from 'buckyos'
import { ConversationEmbed } from 'buckyos/app-frame'

// 页面启动时已调用 buckyos.initBuckyOS()
const iframe = document.querySelector<HTMLIFrameElement>('#agent')!
const embed = new ConversationEmbed({
  systemOrigin: `${location.protocol}//${buckyos.getZoneHostName()}`,
  frame: () => iframe,
  init: {
    target: { kind: 'agent', conversationKey: 'game/42', title: '第 42 局', memoryMode: 'no_read_write' },
    theme: 'light', locale: 'zh-CN',
  },
  onReceipt: receipt => console.log(receipt.requestId, receipt.status),
})
iframe.src = embed.url

// 首次落子时调用 submitMove('move/5', '黑棋 H8')
export function submitMove(requestId: string, text: string) {
  return embed.sendWithReceipt({ requestId, text })
}

// 刷新后重新打开同一局，只调用 recoverMove('move/5')
export function recoverMove(requestId: string) {
  return embed.getRequestStatus(requestId)
}
```

两种调用都返回 `Promise<ConversationEmbedReceipt>`。回执含 `requestId`、`status`，还可能有 `sessionId`、`messageId`、`error`、`retryable`。`onReceipt` 会收到本地排队通知和每次调用的结果。执行状态按需查询，应用自己决定何时再查。查询未命中不会启动推理。

| `status` | 如何处理 |
| --- | --- |
| `queued` | SDK 已排队，仅由 `onReceipt` 报告，关闭页面可能丢失 |
| `accepted` | 消息中心已把消息和投递任务一起写入，返回稳定的 `messageId`。可稍后查询，别另起请求 |
| `running`、`waiting_user` | 对应回合正在执行或等待用户，必要时让用户在系统页回答 |
| `completed` | 对应回合已完成。业务对象是否已经写入仍由应用核实 |
| `failed` | 查看错误码和 `retryable`。登录后或服务恢复后，允许重试的发送继续用原请求号和原内容 |
| `unknown` | 没有拿到确定结果，保留原请求并查询 |
| `not_found` | 当前未查到受理记录。首次发送可能还在路上，旧记录也可能已清理 |

请求号去掉首尾空白后为 1 到 128 个字符，不含控制字符。消息中心在同一用户、应用、会话中按请求号去重。比较的是提交给消息中心的文本（包括追加的路径）与有序对象 ID 列表。相同内容复用原消息，不同内容返回 `conflict`。不同请求号即使内容相同也可以各发一条。受理记录至少保留 30 天，此后按容量清理，实际清理前同号仍命中。清理后重发可能再次执行，不能凭一次未命中就自动补发旧请求。

Agent 正在处理前一条消息时，消息中心仍可受理新消息。收到 `accepted` 后请按原号查询。同一回合处理多条输入时，各自的请求号仍能查到同一个回合的状态。只有自己的 Agent 提供执行状态。Agent 暂时不可用、尚未消费消息或控制命令未产生推理回合时，仍可能只查到 `accepted`。单次受理不限制 Agent 内部的模型调用次数。

握手和调用共用 `receiptTimeoutMs`（默认 30 秒）。`handshake_timeout` 表示还没握手，超时的请求会移出队列。`timeout`、`disposed` 表示调用超时或实例关闭。旧系统页不识别新的请求消息，SDK 不会自动改用 `send`。服务暂不可用时可能得到 `unavailable`，已受理后的投递失败和回合失败分别为 `delivery_failed`、`execution_failed`。不要用新请求号自动重发结果未知的消息。

## 状态、Turn 和错误

除逐条回执外，系统页还提供以下三个会话级回调。

- `onState`：`loading`（正在加载）、`ready`（就绪；会话存在时带 `sessionId`）、`error`（带 `error`，取值见下）。
- `onTurn`：会话当前在做什么。
- `onError`：出错的原因。

`onTurn` 的取值：

| 取值 | 含义 |
| --- | --- |
| `idle` | 空闲 |
| `running` | Agent 正在处理最前面的那条消息 |
| `interrupted` | 处理到一半时 Agent 重启过 |
| `paused` | 已暂停 |
| `answer` | Agent 提了一个问题，在等用户回答 |

错误码：

| 错误码 | 什么时候出现 |
| --- | --- |
| `invalid_params` | `target` 格式不对；`send` 的内容格式不对或超出上限 |
| `not_found` | 用户没有可用的 Agent；指定的会话不存在 |
| `denied` | 应用身份或会话来源不符、权限不足，或旧接口发送失败 |
| `archived`、`deleted` | 原会话已归档或已删除，不会自动切换到别的会话 |
| `memory_mode_conflict` | 业务键对应的会话使用了另一种记忆模式 |
| `login_required` | 需要先在系统页登录 |
| `conflict` | 同一请求号的内容发生了变化 |
| `busy`、`unavailable` | 系统暂时无法受理，可根据回执的重试提示处理 |

另外，系统页自己加载数据失败时，`onState` 收到 `error: 'unavailable'`，这时没有 `onError`。

应用可以用这些信息调整自己的界面，例如 Agent 正在回答时让“讨论”按钮暂时不可用。

## 规则

### 谁能嵌入

系统会话页只回应 Zone 内的嵌入方：嵌入页面的协议要和系统页相同，域名是 Zone 的域名或它的子域名。别的页面得不到任何回应，连握手都不会开始，所以在本机开发服务器（`localhost`）上的页面不能嵌入，要装到 Zone 里调试。

在此基础上，嵌入方还必须是某个应用的网页。每个应用实例有一个网页主机名，页面地址是 `<主机名>.<Zone 域名>`（见[静态网页应用](app-static-web.md)的“访问地址”）。系统页从当前登录用户可用的应用列表里，找声明了这个主机名的应用；找不到时返回 `denied`。

### 应用身份怎么认定

应用是谁，由系统页根据嵌入方的 origin 推出，取它的 AppId（例如 `notes.example.bns.did`）。协议里没有让应用自报身份的字段，应用在 URL 或消息里写的任何内容都不会被当作身份。

消息中心创建会话时，在同一事务中把系统页确定的 AppId 写入会话的界面状态（键 `ui.source`）。之后“本应用建立的会话”就按这个记号判断。应用自己的令牌不能修改会话的界面状态（见下一节），所以应用改不了这个记号。

### 消息里不带什么

- 不带令牌和 Cookie。系统页用的是用户在 Zone 根域名下的登录会话，iframe 的地址里只有一个一次性的随机数和应用页面的 origin：`<systemOrigin>/embed/conversation#bce=<随机数>&po=<应用的 origin>`。
- 系统页不把消息内容回传给应用。逐条回执只包含本应用请求的标识、状态与错误信息。
- 双方收到每条消息都检查来源窗口和 origin，握手还要核对随机数。

## 应用能拿到什么

应用能获取会话与回合状态，以及本应用提交的请求回执。它不能按任意消息 ID 查询其他输入。

应用也不能用自己的令牌去读会话。浏览器里的应用页面拿到的登录令牌，和应用服务自己的令牌一样，都绑定在应用实例上；消息中心 msg-center 收到这样的令牌时，除了检查用户，还要检查应用这一方的权限，而系统给应用的权限策略里没有读写用户会话的规则。列出会话（`msg.list_sessions`）、读取会话消息（`msg.list_session`）、读写会话的界面状态（`ui_session.*`）都会返回 `NoPermission`。用户和权限的整体设计见[权限与隐私](../../doc/zh_CN/permission-and-privacy.md)。

所以目前应用没有办法拿到对话的内容。设计应用时，把对话当作用户和 Agent 之间的事：应用负责把用户带到对话里、把材料附上，结果由用户自己决定怎么用。

## 已知限制

- 应用域名和根域名分别登录。根域名未登录时，系统页在跳转前发出 `login_required`。SDK 会通知 `onState`，未发出的带回执调用会结束，用户登录成功后可用原号重试。普通 `send` 仍等待握手。仅凭握手超时无法推断是否已登录。
- 一个 iframe 只对应一次握手。系统页只接受第一个 `embed.init`，要换 `target` 就重新创建 iframe 和 `ConversationEmbed`。
- 用户没有可用的 Agent 时只能得到 `not_found`，应用应当提示用户先去创建 Agent。
- 旧版本创建的会话在删除时会清除唯一的应用来源标记，恢复时可能返回 `denied`。新版会话保留来源标记，原应用会收到 `deleted`。

## 协议（`buckyos.conversation-embed` v1）

不用 SDK 时，可以直接按协议实现。每条消息都是 `postMessage` 发送的一个对象：

```json
{ "protocol": "buckyos.conversation-embed", "version": 1, "type": "<type>", "payload": { } }
```

应用把 iframe 指向 `<systemOrigin>/embed/conversation#bce=<随机数>&po=<应用的 origin>`。系统页确认嵌入方之后，每 250 毫秒发一次 `embed.hello`，直到收到 `embed.init`。

| `type` | 方向 | `payload` |
| --- | --- | --- |
| `embed.login_required` | 系统页 → 应用 | `{ nonce }`，跳转登录前发出 |
| `embed.hello` | 系统页 → 应用 | `{ nonce }`，等于地址里的随机数 |
| `embed.init` | 应用 → 系统页 | `{ nonce, target, theme, locale, placeholder? }` |
| `embed.update` | 应用 → 系统页 | `{ theme?, locale? }` |
| `embed.send` | 应用 → 系统页 | `{ text, attachments? }` |
| `embed.request` | 应用 → 系统页 | `{ callId, requestId, text, attachments? }` |
| `embed.query` | 应用 → 系统页 | `{ callId, requestId }` |
| `embed.receipt` | 系统页 → 应用 | `{ callId, requestId, status, sessionId?, messageId?, error?, retryable? }` |
| `embed.state` | 系统页 → 应用 | `{ status, sessionId?, created?, error? }` |
| `embed.turn` | 系统页 → 应用 | `{ mode }` |
| `embed.error` | 系统页 → 应用 | `{ code }` |

系统页在收到 `embed.init` 之前，忽略应用发来的其他消息。每次调用用新的 `callId` 匹配响应，同一条输入的重试和查询一直沿用原 `requestId`。

## 例子

下面是一个“和 Agent 讨论当前笔记”的面板：点按钮时创建 iframe，把笔记作为附件发过去；Agent 回答期间按钮不可用。

```ts
import { buckyos } from 'buckyos'
import { ConversationEmbed, type ConversationEmbedTurnMode } from 'buckyos/app-frame'

// 页面启动时已经调用过 buckyos.initBuckyOS()，用户也已登录
let embed: ConversationEmbed | null = null

export function discuss(notePath: string, panel: HTMLElement, button: HTMLButtonElement) {
  if (!embed) {
    const iframe = document.createElement('iframe')
    iframe.style.cssText = 'width:100%;height:100%;border:0'
    iframe.allow = 'clipboard-write'
    panel.replaceChildren(iframe)
    embed = new ConversationEmbed({
      systemOrigin: `${location.protocol}//${buckyos.getZoneHostName()}`,
      frame: () => iframe,
      init: { target: { kind: 'agent', memoryMode: 'no_write' }, theme: 'light', locale: navigator.language, placeholder: '问问这篇笔记' },
      onState: (state) => { panel.dataset.status = state.status },
      onTurn: (mode: ConversationEmbedTurnMode) => { button.disabled = mode === 'running' },
      onError: (code) => { if (code === 'not_found') panel.textContent = '还没有可用的 Agent。' },
    })
    iframe.src = embed.url
  }
  embed.send({ text: '我们来讨论这篇笔记', attachments: [{ kind: 'cyfs-path', path: notePath }] })
}

export function closePanel(panel: HTMLElement) {
  embed?.dispose()
  embed = null
  panel.replaceChildren()
}
```

这里用了 `no_write`：讨论笔记时说的内容不进入 Agent 的长期记忆。

更多参考：

- Text Editor 的“和 Agent 讨论”：`src/apps/text_editor/src/ui/App.tsx` 里的 `AgentPanel`，在编辑区旁边嵌入对话，并把当前文档作为附件发过去。
- Desktop 的端到端测试 `src/frame/desktop/tests/e2e/pages/conversation-embed.spec.ts`：一个只按协议收发消息的假应用页面，覆盖发送消息、回答 Agent 的提问、停止 Turn 和拒绝的情况。

## 对应实现

- `../buckyos-websdk/src/app-frame.ts`：`ConversationEmbed`、`ConversationEmbedHost`、协议常量、消息校验和上限、`originInZone`
- `../buckyos-websdk/src/content.ts`：`TransferableContentRef` 与 `isTransferableRef`
- `../buckyos-websdk/tests/conversation_embed.test.ts`：协议单测
- `src/frame/desktop/src/main.tsx`：`/embed/conversation` 路由
- `src/frame/desktop/src/components/conversation/embed/ConversationEmbedApp.tsx`：系统会话页：嵌入方检查、从 origin 认定应用、`target` 解析、发送、状态与 Turn
- `src/frame/desktop/src/components/conversation/agentSessions.ts`：会话的 `ui.source` 记号
- `src/frame/desktop/src/app/messagehub/conversationBackend.ts`：默认 Agent、会话列表、发送消息和附件
- `src/frame/desktop/src/api/app_mgr.ts`：应用列表与网页主机名
- `src/frame/desktop/tests/e2e/pages/conversation-embed.spec.ts`：端到端测试
- `src/apps/text_editor/src/ui/App.tsx`：`AgentPanel` 示例
- `src/kernel/buckyos-api/src/msg_center_client.rs`：`SessionMemoryMode`
- `src/kernel/buckyos-api/src/rbac_config.rs`：`app` 角色的权限策略
- `src/frame/msg_center/src/owner_session.rs`：会话读写的身份与权限检查
- `src/frame/msg_center/src/app_conversation.rs` 负责来源检查、幂等受理与查询
- `src/frame/opendan/src/ui.rs` 按消息 ID 查找处理它的回合
