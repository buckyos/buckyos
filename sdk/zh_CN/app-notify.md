# 给用户发通知

应用有事要告诉用户，或者要用户做个决定时，可以通过消息中心 msg-center 给用户发一条系统通知。这篇写给应用开发者，讲通知是什么、和普通消息有什么不同、`notify.send` 的参数、用户在哪里看到通知、应用发通知要声明的权限，以及 TypeScript 和 Rust 的用法。读完你应当能让应用给自己的用户发通知、向用户提问并拿到回答。应用怎么登录、怎么拿到 msg-center 的客户端，见 [BuckyOS Runtime](runtime.md)。

## 通知是什么

一条通知是 msg-center 投给某个 Zone 用户的一件事。它有两类：

| `kind` | 用途 | 状态看哪里 |
| --- | --- | --- |
| `notice` | 告诉用户一件事，不需要回答 | msg-center 里这条通知的记录：已读、已忽略 |
| `input` | 向用户提问，等用户回答 | 系统为它创建的一个人工任务（任务管理服务 TaskMgr 里分配给用户的任务）；回答就是任务的结果 |

每条通知有一个 ID（`nt-` 开头）和一个状态。发送方可以随时读取状态、等待回答，或者撤销它。

### 和消息的区别

MessageHub（消息中心的界面）里的普通消息是人、Agent、群之间的对话，有上下文，用户可以接着回复。通知不一样：

- 应用的通知不进入任何对话。它出现在“系统通知”里，那里不能打字，用户只能在通知卡片上忽略或回答；`notice` 显示出来就算读过，不用逐条确认。
- 通知有明确的状态，发送方能查到用户有没有处理、怎么回答的。
- 同一件事用同一个幂等键（`idempotency_key`）发，不会重复打扰用户。
- 用户可以按应用关掉通知。

所以通知适合“需要用户知道或决定的事”：备份完成了、同步遇到冲突要用户选、某项任务需要用户确认。想让用户和 Agent 讨论问题，用[在应用里嵌入和 Agent 的对话](app-conversation-embed.md)。

## 用户在哪里看到

- MessageHub 的“系统通知”。它按来源分成三个会话：“待办”（`todo`，系统服务派给用户的事）、“智能体”（`agent`，Agent 发的）和“应用通知”（`app`）。第三方应用发的通知都在“应用通知”里。每条通知是一张卡片，显示应用的 AppId、`source.operation`、标题和正文，`source.link` 显示成“打开相关页面”的链接，写法见下文“[`source.link` 怎么写](#sourcelink-怎么写)”。`notice` 的卡片可以忽略，`input` 的卡片上可以直接选择或填写回答。
- 每条通知有一个链接 `https://<Zone 域名>/messagehub?notify=<通知 ID>`，就是返回结果里的 `url`，打开后定位到这张卡片。应用可以把它放在自己的页面里。
- 铃铛：手机布局在主屏顶部，桌面布局在任务栏。它的数字包括还没处理（`open`）的通知，点开可以看到列表。
- 桌面布局里，`timely` 及以上的新通知还会在右上角弹出提示；`normal` 只让铃铛的数字加一。标签页标题前的数字是未读消息数加铃铛的数字。
- “设置 → 通知”里列出声明了要发通知的应用，用户可以逐个关掉。

应用发的通知在“应用通知”里放一条记录。`quiet` 的 `notice` 发出时就是 `read`：不弹提示，不进铃铛，不计数，只在“应用通知”里留一条记录。`quiet` 的 `input` 照常等待回答。请用 `notify.get` 查看通知状态。

### 什么时候算已读

用户不需要逐条确认，看到就算读过：

- `notice` 的卡片在屏幕上停留约 1 秒（页面在前台、窗口有焦点、卡片没有被遮住）就变成 `read`。
- 从铃铛的一行、右上角的提示、BuckyOS App 的 Activity 或原生提醒点开一条 `notice`，也变成 `read`，不管它去的是卡片还是 `source.link` 的页面。提示自己消失、被关掉，或者只是出现在列表里，都不算。
- `input` 看到不等于回答：它一直是 `open`，留在铃铛和“待处理”里，直到用户回答、忽略，或者它过期、被撤销。
- “全部标为已读”包括 `notice`，不包括没回答的 `input`。

“系统通知”的每个会话可以按“待处理”（没回答的 `input`）和“已处理”（已结束的通知和读过的 `notice`）筛选。

系统下载失败时，同一账号的各端都能看到通知和未读角标。浏览器桌面仅在本浏览器发起下载、页面可见且收到新通知时距失败不超过 60 秒的情况下弹出提示。消息中心用任务结束时间填写 `source.occurred_at_ms`，旧通知缺少这个字段时桌面使用通知创建时间。点击提示可打开对应任务。关闭提示或等它自动消失会保留未读状态，在任一端点开它或看到它的卡片后，其他端刷新时会同步已读。这个弹窗规则只用于系统下载，应用自行上报的失败任务沿用原有提醒方式。

### 事件类型和状态

普通通知沿用原请求即可。`notify.get` 和 `notify.list` 返回的 `delivery_mode` 表示投递范围，缺省为 `standard`。`center_only` 只进入系统通知中心。`conversation_only` 用于智能体的私聊问题，用户在消息中作答。授权等待者可用 `include_questions: true` 查询这些问题，按 `next_cursor` 读完所有页。问题的 `question.session_id` 和 `question.msg_id` 属于接收人。

`activity_policy` 默认是 `keep`，已读通知可回看。`hidden` 在 Activity 中隐藏，`unread_only` 只显示未读项。已清理、过期或撤销的条目不再显示。读消息、打开窗口和回答问题是独立操作。显式标记已读用 `notify.ack`，清理普通通知用 `notify.dismiss`。忽略问题会结束人工任务，应先让用户确认。

已获准发送通知的应用可以报告自己创建并执行的失败任务。发送 `notice`，级别为 `timely`，目标用户为任务创建者，幂等键用 `task:failed:<task_id>:<用户 ID>`。在 `source` 中填写 `event_type: "task.failed"`、`subject_task_id` 和本应用的 `/app/<AppId>?taskid=<编码后的任务 ID>`。服务端核实终态和归属。系统下载、模型故障、社交和协作事件由相应服务发送。业务任务 ID 与答题用的 `task_id` 分开。可选的 `group_key` 用于分组，`occurred_at_ms` 记录业务时间。

## 发送：`notify.send`

msg-center 是 kRPC 服务，挂在 `/kapi/msg-center`。SDK 已经封装好了，请求是这样的：

```json
{
  "to_user": "alice",
  "kind": "input",
  "level": "normal",
  "prompt": { "title": "是否覆盖旧版本？", "message": "目标目录里已有同名文件。", "controls": [] },
  "source": { "operation": "同步文件夹 Photos", "link": "/app/sync.example.bns.did/conflicts/42" },
  "expires_at_ms": 1796383000000,
  "idempotency_key": "sync:conflict:42"
}
```

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `to_user` | 是 | 目标用户的 Zone 用户 ID。应用只能通知自己的用户：应用服务是实例的所有者，网页里是当前登录的用户 |
| `kind` | 是 | `notice` 或 `input` |
| `level` | 否 | `quiet`、`normal`、`timely`、`urgent`，缺省 `normal`。表示希望多强地触达用户，具体怎么做由系统决定 |
| `prompt` | 是 | 标题、正文和控件，见下文。必须有标题；没有 `title` 时用 `message` 当标题，超过 200 个字符的部分截掉 |
| `source` | 否 | 这条通知从哪里来。应用常用的是 `operation`（一句话说明这是为了什么）和 `link`（应用里和这件事有关的页面，见下文“[`source.link` 怎么写](#sourcelink-怎么写)”）。`source.app_id` 由 msg-center 按调用方的身份填写，应用填的值会被覆盖 |
| `category` | 否 | 不用填。msg-center 按调用方推导，应用的通知总是 `app`；填了别的值会被拒绝 |
| `expires_at_ms` | 否 | 截止时间（Unix 毫秒）。到期后 `notice` 被归档，`input` 的任务被撤销，状态变成 `expired`。msg-center 每 30 秒检查一次。不填就不过期 |
| `idempotency_key` | 是 | 幂等键。同一个调用方用同一个键再发，返回的是第一次创建的那条通知，内容不同也一样，不会重复投递。发送中途失败时，用同一个键重发就能从断点继续 |

`prompt` 的格式和人工任务的提问相同（`HumanTaskPrompt`）：

- `notice` 不需要控件，`controls` 留空；填了也会被清掉。
- `input` 的约定：有选项时放一个 `id` 为 `option` 的单选控件，要用户写字时放一个 `id` 为 `text` 的文本框。SDK 的 `inputPrompt()`（Rust 是 `input_prompt()`）按这个约定生成。`controls` 为空的 `input` 会得到一个文本框。

返回的是这条通知的视图 `NotifyView`，常用的字段：

```json
{
  "notify_id": "nt-9fe8e5c1da654fa59f8180f37d6df953",
  "url": "https://test.buckyos.io/messagehub?notify=nt-9fe8e5c1da654fa59f8180f37d6df953",
  "to_user": "alice",
  "kind": "input", "category": "app", "level": "normal",
  "status": "answered",
  "source": { "app_id": "notes.alice.bns.did" },
  "task_id": "t-…",
  "result": { "action": "answer", "values": { "option": "yes" }, "submitted_by": "alice", "committed_by": "alice|system:control-panel" }
}
```

状态：

| 状态 | `notice` | `input` |
| --- | --- | --- |
| `open` | 还没处理 | 等待回答 |
| `read` | 用户看到了卡片、点开了它，或者被确认（`ack`）；`quiet` 的发出时就是 | 不会出现 |
| `answered` | 不会出现 | 已回答（`result.action` 为 `answer`） |
| `dismissed` | 被忽略 | 用户选择了忽略（`result.action` 为 `dismiss`） |
| `expired` | 过期 | 过期，任务被撤销 |
| `canceled` | 被发送方撤销，原因在 `closed_reason`；`resolved` 时卡片显示“已解决” | 任务因为其他原因被撤销，原因在 `closed_reason` |

`open` 和 `read` 表示还没结束，其余四个是最终状态。

### `source.link` 怎么写

`source.link` 是用户点“打开相关页面”后去的页面。有两种写法：

| 页面 | 写法 | 例子 |
| --- | --- | --- |
| 本应用里要以用户本人身份看的页面 | 应用在 Desktop 里的地址：`/app/<AppId>`，后面接应用站点上的路径、查询参数和 `#` 片段 | `/app/sync.example.bns.did/conflicts/42`；站点首页带参数的 `/?daily=42` 写成 `/app/sync.example.bns.did?daily=42` |
| 公开页面，或者别的网站 | 完整的 `http://` 或 `https://` 地址 | `https://example.com/help` |

用户点开第一种链接时，系统先用桌面会话给应用建立会话，再进入这一页，路径、查询参数和片段原样保留。浏览器的 Desktop 按[应用的窗口声明](app-types.md#在浏览器中打开-web-应用)选择打开方式，电脑默认在桌面窗口里打开，手机默认打开独立网页。用户无权访问、应用没有运行时，系统会说明原因。这种写法不含 Zone 域名，应用服务在后台发通知时也能用。

应用站点的完整地址（`https://<应用主机名>.<Zone 域名>/…`，在应用的网页里就是 `${location.origin}/…`）也可以用：MessageHub 认得已安装应用的站点，同样先建立会话再进入。区别在 MessageHub 之外：这个地址被复制到别处直接打开时，浏览器里如果没有应用的会话，应用会要用户再登录一次；`/app/<AppId>…` 在哪里打开都先建立会话。BuckyOS 0.7.1 及更早的版本把应用站点的完整地址当普通链接打开，不建立会话。

另外：

- 不要在链接里放会话、令牌或授权码。会话由系统在打开时建立；同一用户的其他应用也能读到通知。
- 链接里不能有反斜杠和控制字符，不能以 `//` 开头；`/app/<AppId>` 后面的部分最长 4096 个字符。`http`、`https` 以外的协议不会显示成链接。

## 读取、等待和撤销

| 方法 | 作用 |
| --- | --- |
| `notify.get {notify_id}` | 读取一条通知的当前状态 |
| `notify.list {…}` | 列出用户的通知，按创建时间倒序。可选的过滤条件有 `status`（数组）、`kind`、`category`、`app_id`、`agent_did`、`session_id`、`goal_id`、`since_ms`；分页用 `limit`（缺省 50，最多 200）和返回的 `next_cursor` |
| `notify.cancel {notify_id, reason?}` | 撤销自己发的通知。`input` 的任务以撤销结束；已经结束的通知保持原样 |
| `notify.ack {notify_id}` | 把一条 `notice` 标为已读 |
| `notify.dismiss {notify_id}` | 忽略一条 `notice` |

`input` 不能 `ack` 或 `dismiss`，它的回答是提交给 TaskMgr 的任务结果，先提交的生效。MessageHub 在提交期间锁定同一问题的所有卡片，收到任务回执后显示实际生效的回答。

如果提交后连接中断，卡片会区分“结果待核对”和已确认的“已提交”。点“重新核对”只查询原任务，不会再次提交。应用自行实现答题时，也应保留 `commit_result` 返回的任务。未收到回执时，按原 `task_id` 调用 `get_task` 核对结果，避免因通知刷新失败而重复提交。

等待回答要给截止时间：SDK 的 `waitNotify()`（Rust 是 `runtime.wait_notify()`）先读一次状态，然后每隔 0.5 秒、逐次加倍、最长 30 秒轮询，通知结束或过了截止时间就返回最后的视图。给它一个 kevent（内核事件通知）客户端时，任务一有变化就会提前醒来。

另外三个方法 `notify.summary`（角标计数）、`notify.list_apps`、`notify.set_app`（按应用的开关）只给系统自己的页面用，应用调用会得到 `NoPermission`。

## 发送方的约定

系统不替应用改等级，也不限频、不合并。通知打不打扰用户、什么时候结束，由发送方负责。

### 用对等级

| 内容 | 等级 |
| --- | --- |
| 成功类的消息：备份完成、导出完成、有人关注了你 | `quiet`。只在“应用通知”里留一条记录，不计数，不提示 |
| 失败，或者用户正在等的结果 | `normal`。铃铛的数字加一 |
| 用户现在就该知道的事：正在用的功能中断了、他发起的任务失败了 | `timely`。另外弹出提示 |
| 不处理会有损失的事 | `urgent` |

### 结束自己发的通知

- **状态恢复时撤回。** 通知说的是一种状态（余额用完、证书异常、连续失败）时，状态恢复后用 `notify.cancel {notify_id, reason: "resolved"}` 撤回。卡片显示“已解决”，不再计数，用户不用再去看一件已经不存在的事。
- **业务办完时撤回或结案。** 通知请用户去办一件事，这件事办完了（不管是不是从通知进去办的），同样撤回。
- **需要用户再作决定时给一个能点的入口。** 发 `input`，或者用 `source.link` 指到应用里的确认页面。不要只发一段文字报告，让用户自己去找在哪里决定。
- **结果带上来源。** 报告一件事的结果时，用 `source.operation` 说明它是哪一次请求的结果，用 `source.link` 指回那次请求，用户能从结果回到原来的请求。

撤回要用通知的 ID。发送时记下返回的 `notify_id`；没有记下时，用同一个幂等键再发一次 `notify.send`，返回的就是原来那条通知。

```ts
const low = await msgCenter.notifySend({
  to_user: 'alice',
  kind: 'notice',
  level: 'timely',
  prompt: { title: '同步已暂停', message: '存储空间已满。' },
  source: { operation: '同步', link: '/app/notes/settings/storage' },
  idempotency_key: 'sync:paused:storage-full:2026-10-11',
})
// 空间恢复、同步重新开始以后
await msgCenter.notifyCancel(low.notify_id, 'resolved')
```

## 应用的通知权限

### 声明

应用要在 `app.json` 的 `permissions` 里声明下面这一项，才能发通知：

```json
{ "scope_path": "msg-center/notify", "required": false, "actions": ["write"], "exp": null }
```

服务端只看 `scope_path` 和 `exp`（过期时间，`null` 表示一直有效）。`app.json` 的其他写法见[静态网页应用](app-static-web.md)。

- 安装时，这一项默认是批准的，即使 `required` 为 `false`。在桌面里安装时，用户会在权限列表里看到“给你发通知”，可以取消勾选。
- 升级到第一个声明它的版本时，同样默认批准，不需要再确认。
- 装好之后，用户在“设置 → 通知”里按应用开关。用户没有动过开关时，以安装时是否批准为准。开关保存在 msg-center 里，应用自己改不了。

### 发送时的检查

应用（应用服务，或者浏览器里打开的应用页面）调用 `notify.send` 时：

| 情况 | 结果 |
| --- | --- |
| 没有声明、声明已过期，或者应用已经不在了 | 错误码 `NOTIFY_NOT_DECLARED` |
| 用户关掉了这个应用的通知 | 错误码 `NOTIFY_DISABLED`，`data.app_instance_id` 是应用实例 ID |
| 通知别的用户 | `NoPermission` |

读取、列出、撤销、`ack`、`dismiss` 不受开关影响。收到 `NOTIFY_DISABLED` 时不要重试，那是用户的选择；需要的话，在应用自己的界面里告诉用户通知已关闭。

### 应用以用户的身份操作通知

应用对通知的读取和处理，是以它所属用户的身份进行的：

- 应用可以读取、列出这个用户的全部通知，不只是自己发的，也包括别的应用和 Agent 发的；
- 可以确认或忽略这个用户的任何 `notice`；
- 只能撤销自己发的通知；
- 可以向 TaskMgr 提交 `input` 的回答。

所以 `result.committed_by` 很重要：它记录了是谁提交的回答，格式是 `<用户>|<来源>`。用户在 MessageHub 的卡片上回答时，它是 `<用户>|system:control-panel`；应用自己提交时是 `<用户>|app:<应用实例 ID>`。系统的身份和权限模型见[权限与隐私](../../doc/zh_CN/permission-and-privacy.md)。

## 用法

### TypeScript

浏览器里的应用页面、Node.js 或 Deno 写的脚本应用都用 SDK 的 `MsgCenterClient`。下面是网页里的例子：

```ts
import { buckyos, inputPrompt, waitNotify, NOTIFY_ERR_DISABLED } from 'buckyos'

await buckyos.initBuckyOS('sync.example.bns.did')
const account = await buckyos.getAccountInfo()
if (!account) throw new Error('not signed in')
const msgCenter = buckyos.getMsgCenterClient()

// 告诉用户一件事
try {
  await msgCenter.notifySend({
    to_user: account.user_id,
    kind: 'notice',
    prompt: { title: '同步完成', message: 'Photos 文件夹已同步。' },
    source: { operation: '同步文件夹 Photos', link: '/app/sync.example.bns.did/history' },
    idempotency_key: 'sync:done:2026-12-04',
  })
} catch (error) {
  if ((error as { code?: string }).code === NOTIFY_ERR_DISABLED) console.info('用户关掉了本应用的通知')
  else throw error
}

// 向用户提问，最多等 1 小时
const deadline = Date.now() + 3_600_000
const view = await msgCenter.notifySend({
  to_user: account.user_id,
  kind: 'input',
  prompt: inputPrompt('是否覆盖旧版本？', '目标目录里已有同名文件。', [
    { value: 'yes', label: '覆盖' },
    { value: 'no', label: '保留' },
  ]),
  expires_at_ms: deadline,
  idempotency_key: 'sync:conflict:42',
})
const done = await waitNotify(msgCenter, view.notify_id, deadline, { kevent: buckyos.getKEventClient() })
if (done.status === 'answered') {
  console.log('用户选择了', done.result?.values?.option)
} else {
  await msgCenter.notifyCancel(view.notify_id, 'no_longer_needed')
}
```

类型和 Rust 同名同字段（snake_case）。`MsgCenterClient` 上的方法是 `notifySend`、`notifyGet`、`notifyList`、`notifyAck`、`notifyDismiss`、`notifyCancel`。常用的辅助函数：

- `inputPrompt(title, message, options, allowText = false)`：按约定生成 `input` 的提问；
- `waitNotify(msgCenter, notifyId, deadlineMs, { kevent? })`：等到结束或截止；
- `isNotifyClosed(status)`：状态是不是最终状态；
- `promptOptions(prompt)`、`validateNotifyAnswer(answer, prompt)`、`answerNotify(msgCenter, taskMgr, notifyId, answer)`：给自己做回答界面的系统页面用，一般应用用不到；
- 常量 `NOTIFY_ERR_NOT_DECLARED`、`NOTIFY_ERR_DISABLED`。

### Rust

应用服务进程里，Runtime 初始化并登录之后（见 [BuckyOS Runtime](runtime.md)）：

```rust
use buckyos_api::*;

async fn ask_owner(owner: &str, now_ms: u64) -> std::result::Result<(), RPCErrors> {
    let runtime = get_buckyos_api_runtime()?;
    let msg_center = runtime.get_msg_center_client().await?;

    // 告诉用户一件事
    let notice = NotifySendReq::notice(owner, "同步完成", "Photos 文件夹已同步。", "sync:done:2026-12-04");
    match msg_center.notify_send(notice).await {
        Err(e) if e.detail().is_some_and(|d| d.code == NOTIFY_ERR_DISABLED) => {
            println!("用户关掉了本应用的通知");
        }
        other => {
            other?;
        }
    }

    // 向用户提问，最多等 1 小时
    let deadline = now_ms + 3_600_000;
    let mut ask = NotifySendReq::input(
        owner,
        "是否覆盖旧版本？",
        "目标目录里已有同名文件。",
        vec![HumanPromptOption::new("yes", "覆盖"), HumanPromptOption::new("no", "保留")],
        false,
        "sync:conflict:42",
    );
    ask.expires_at_ms = Some(deadline);
    let view = msg_center.notify_send(ask).await?;
    let view = runtime.wait_notify(&view.notify_id, deadline).await?;
    if view.status == NotifyStatus::Answered {
        let option = view.result.as_ref().and_then(|r| r.option());
        println!("用户选择了 {:?}", option);
    } else {
        msg_center
            .notify_cancel(&view.notify_id, Some("no_longer_needed".to_string()))
            .await?;
    }
    Ok(())
}
```

应用服务的 `owner` 就是实例的所有者，即环境变量 `BUCKYOS_OWNER_USER_ID`。Rust 这边还有 `input_prompt()`、`prompt_options()`、`NotifyAnswer` 和 `runtime.answer_notify()`，含义与 TypeScript 的同名函数相同。

## 不要这样用

- 不要把“已发出”“已读”当成“已回答”。`input` 的回答只看 `status` 和 `result`。
- 不要写没有截止时间的等待循环。`waitNotify` / `wait_notify` 一定要给截止时间，最好和 `expires_at_ms` 一致。
- 不要自己另存一份通知状态，需要时用 `notify.get` 查。
- 不要用通知代替对话。应用的通知不会出现在任何对话历史里。
- 不要为同一件事每次换一个幂等键，用户会收到很多条重复的通知。
- 不要用 `normal` 及以上发成功类的消息，它们会占着铃铛的数字。
- 不要在状态恢复、事情办完以后把通知留着，撤回它。
- 不要在通知里放只该本应用看到的内容。同一用户的其他应用也能读到这些通知。
- 收到 `NOTIFY_DISABLED` 后不要重试。

## 对应实现

- `src/kernel/buckyos-api/src/msg_notify.rs`：请求、视图、状态、错误码、`NotifySendReq::notice` / `input`、`input_prompt`
- `src/kernel/buckyos-api/src/msg_center_client.rs`：Rust 的 `notify_send` 等客户端方法
- `src/kernel/buckyos-api/src/runtime.rs`：`wait_notify`、`answer_notify`
- `src/kernel/buckyos-api/src/taskdata.rs`：`HumanTaskPrompt`、`HumanPromptOption`
- `src/kernel/buckyos-api/src/permission.rs`：`APP_PERMISSION_NOTIFY`（`msg-center/notify`）
- `src/kernel/buckyos-api/src/rbac_config.rs`：`obj://msg-center/notify` 的权限策略
- `src/frame/msg_center/src/notify.rs`：`notify.*` 的实现：调用方身份、发送、投递、状态、过期检查
- `src/frame/msg_center/src/notify_apps.rs`：应用的声明检查和用户开关
- `src/frame/control_panel/src/app_install_planner.rs`：安装和升级时默认批准通知权限
- `src/frame/control_panel/src/app_installer.rs`：升级时通知权限不要求重新确认
- `../buckyos-websdk/src/msg_center_client.ts`：TypeScript 的 `notifySend` 等方法、`inputPrompt`、`waitNotify`、`answerNotify`
- `src/frame/desktop/src/app/messagehub/notify/`：MessageHub 的通知卡片
- `src/frame/desktop/src/desktop/tray/TrayButtons.tsx`、`notificationHints.ts` 和 `src/frame/desktop/src/api/downloadOrigins.ts`：通知铃铛、浏览器弹窗和下载发起端识别
- `src/frame/desktop/src/desktop/DesktopTaskbar.tsx`、`TaskbarParts.tsx` 和 `src/frame/desktop/src/presentation/documentHead.ts`：任务栏的铃铛、MessageHub 图标的未读数、标签页标题的未读数
- `src/frame/desktop/src/app/settings/pages/NotificationsPage.tsx`：“设置 → 通知”

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [System Notify：App 通知用户的接口](<../../design/message_hub/System Notify.md>)
- [Message Center](<../../design/message_hub/Message Center.md>)
