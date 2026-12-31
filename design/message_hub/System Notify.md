# System Notify：App 通知用户的接口

本文面向 App 开发者，说明 App 怎样通过 msg-center 给 Zone 用户发通知、向用户提问并等待回答。接口定义在 `buckyos-api` 的 `msg_notify.rs`（Rust）与 `buckyos-websdk` 的 `msg_center_client.ts`（TS）；服务端实现在 `src/frame/msg_center/src/notify.rs`。

## 1. 概念

标准投递的通知在 msg-center 里有一条 `kind = notify` 的消息，结构化内容放在 `content.machine`（intent `buckyos.notify`，数据见 §5）。通知有两类：

| `kind` | 用途 | 状态的真相 |
|---|---|---|
| `notice` | 告诉用户一件事，不需要回答 | msg-center 中这条消息的记录（已读、归档） |
| `input` | 向用户提问，需要回答 | 另挂的 TaskMgr 人工任务（HumanSet，schema `human.input/v1`）；回答就是任务结果 |

Desktop 移动端状态栏的铃铛（蓝色计数）列出该用户所有 `open` 的通知（`notify.list {status: [open]}`，计数来自 `notify.summary`），点击后按最新的通知视图打开已核实的业务对象或卡片。“设置 → 通知”里按应用开关（§4.1）。用户在 MessageHub 的“系统通知”里看到通知：按对用户的重要程度分为三个会话——**待办**（`todo`）、**Agent**（`agent`）、**应用通知**（`app`），每条通知是其中一张卡片，可以原地回答、确认或忽略。统一链接 `https://<zone host>/messagehub?notify=<notify_id>` 打开这张卡片。

### 1.1 投递和展示

发送服务把业务事件放在可选的 `source.event_type` 中。msg-center 先验证发送主体、接收人、等级和目标，任务事件还要核对 TaskMgr 中已提交的终态。验证失败不会创建通知或人工任务。发送方无法指定投递模式、展示策略或可信身份。用 `source.subject_task_id` 指向业务任务，保留 `task_id` 给人工答题任务。`group_key` 只供展示分组，`occurred_at_ms` 可表达事件原时间。排序游标仍取 `created_at_ms + notify_id`。

| `delivery_mode` | 来源 | 投递与查询 |
| --- | --- | --- |
| `standard` | 未传事件类型，包括历史数据 | 原分类卡片、按等级分配副本，沿用下文规则 |
| `center_only` | 已验证的任务失败、模型中断、服务商余额、好友、关注、评论、定时发布失败 | 只投分类卡片。接入的下载用 `download/v1` revision 3，终态由服务端接管，revision 2 仍在客户端提示 |
| `conversation_only` | 绑定用户的 Agent 发送 `agent.question` | 在接收人私聊中写入带 `buckyos.agent.question` 的普通 Chat，可另投已选 Tunnel。无 `home`，`question` 指明接收人的消息和会话。默认列表和摘要均排除，等待者使用 `include_questions: true` 遍历游标 |

`activity_policy` 默认 `keep`，已读和已答可回看。`hidden` 隐藏 IM 提问，`unread_only` 只保留 open，后者预留给单独批准的重要成果。各端排除 dismissed、expired 和 canceled。阅读 IM 不提交答案，查看输入卡片也不结束任务。普通通知显式确认用 `notify.ack`，清理用 `notify.dismiss`。业务页面没有可信到达回执时保留显式确认。客户端不得根据预加载、创建窗口或切到后台确认已读。

来自 `system:aicc` 的 `ai.provider_balance` 通知（`notice`、`timely`）可以使用固定路径 `/app/my-sn-account`。桌面和 BuckyOS App 只对这个发送者、事件和精确路径直接打开“我的 SN 账号”。通知不携带登录凭证。其他服务商仍可给出 HTTP(S) 余额页或省略链接。

`source.link` 是业务页面。`url` 保留原站内详情入口，问题没有主记录时按 `question` 恢复原消息。外部默认输出 HTTPS，部署并验证 Zone 的 Jump 后可在 msg-center 设置 `BUCKYOS_NOTIFY_JUMP_HOST` 为完整桌面主机名。只有和目标主机完全一致时才附加绑定该 Zone 的 Jump。普通主机和 `sys.` 使用同一组 SDK 样例，后者包含 `desktop=sys`。不把 Jump 或 scheme 写回业务字段。

`notifies.row_json` 沿用原有 source 对象和投递进度，新增键均可省略，不增加 SQL 列、必填字段或投递状态值。`locale` 是发送时收件人的语言，恢复投递时标签仍用它。策略由事件投影，问题锚点由已提交的 native delivery 和收件人推导。无事件的行仍按原规则读取。恢复使用原请求者与幂等键，清理不会删除去重依据。旧版客户端可能把 revision 3 下载的终态再弹一次。先升级读取端和 TaskMgr，再启用发送端，回退时保留支持新问题的读取端。

### 1.2 文案的语言

文案由发送方写好，按收件人账号的语言（`users/<user>/desktop/default/appearance` 的 `locale`）在发送时确定，存下来的就是文字，之后换语言不改已发出的通知。Telegram 等渠道直接显示这段文字，所以不能只在界面里翻译。

- 系统服务自己写的通知用 `buckyos-api` 的 `notice_text(locale, key, vars)`，`locale` 取自 `user_locale(user)`。文案在 `src/kernel/buckyos-api/src/notice_text/<语言>.toml`，十种界面语言都要有，缺条目或变量对不上时单元测试失败。读不到语言时用英文。
- 下载失败和模型中断的通知，msg-center 核对任务后自己按收件人的语言重写标题和说明，发送方写的文字不采用。
- msg-center 加的标签（分类会话的标题、正文里的“选项”“处理”）同样用收件人的语言。
- 用户、模型或脚本写的内容（评论正文、Agent 的提问、Goal 的通知）原样发送。

## 2. 方法

kRPC 服务 `msg-center`（`/kapi/msg-center`）：

| 方法 | 调用方 | 作用 |
|---|---|---|
| `notify.send` | 发送方 | 发出通知，返回 `NotifyView` |
| `notify.get {notify_id}` | 发送方、目标用户、系统服务 | 读取当前状态 |
| `notify.list {…}` | 同上 | 列出调用方所属用户的通知 |
| `notify.cancel {notify_id, reason?}` | 发送方、系统服务 | 撤销；`input` 的任务以 Canceled 关闭 |
| `notify.ack {notify_id, on_behalf?}` | 目标用户 | `notice` 标为已读 |
| `notify.dismiss {notify_id}` | 目标用户 | `notice` 忽略（归档） |
| `notify.summary {}` | 用户自己（系统页面）、系统服务 | 角标用的计数，见 §2.4 |
| `notify.list_apps {}`、`notify.set_app {app_instance_id, enabled}` | 同上 | 按应用的通知开关，见 §4.1 |

回答 `input` 不走 msg-center，而是直接向 TaskMgr 提交任务结果（`commit_result`，带 `expected_revision`，先到先得）。SDK 的 `answer_notify` / `answerNotify` 封装了这一步；`notice` 调用它时等同于 `ack` / `dismiss`。

### 2.1 `notify.send` 请求

```json
{
  "to_user": "alice",
  "kind": "notice | input",
  "level": "quiet | normal | timely | urgent",
  "prompt": { "title": "…", "message": "…", "controls": [] },
  "source": { "session_id": "…", "goal_id": "…", "operation": "一句话：这是为了什么", "link": "App 自己的相关页面" },
  "expires_at_ms": 0,
  "idempotency_key": "…"
}
```

- `to_user`：目标用户的 Zone 用户名。
- `prompt` 就是 TaskMgr 的 `HumanTaskPrompt`。`input` 的约定：有选项时放一个 `Choice{id: "option", options}`，需要文字时放一个 `TextInput{id: "text"}`；`input_prompt(title, message, options, allow_text)` / `inputPrompt(...)` 按这个约定生成。`notice` 的 `controls` 为空。
- `level` 缺省 `normal`，表示“期望多强地触达”，具体投到哪里由系统决定，可能随版本变化（§3）。
- `source.app_id`、`source.agent_did` 由 msg-center 按调用方身份填写，调用方填了也会被覆盖。
- `category` 由 msg-center 推导：调用方是 Agent 时为 `agent`，其余为 `app`。只有系统服务可以显式指定（例如 `todo`）；普通 App 指定了不同的分类会被拒绝。
- `expires_at_ms`：到期后 `notice` 归档、`input` 的任务被撤销，状态为 `expired`。缺省不过期。
- `idempotency_key`：同一调用方、同一个 key 返回同一条通知，不会重复投递。中途失败时用同一个 key 重调即可从断点继续。

### 2.2 `NotifyView`

```json
{
  "notify_id": "nt-…",
  "url": "https://<zone host>/messagehub?notify=nt-…",
  "to_user": "alice",
  "kind": "input", "category": "app", "level": "normal",
  "status": "open | read | answered | dismissed | expired | canceled",
  "prompt": { … },
  "source": { "app_id": "…", "agent_did": null, … },
  "created_at_ms": 0, "expires_at_ms": null,
  "closed_at_ms": null, "closed_reason": null, "acked_by": null,
  "task_id": "…",
  "result": { "action": "answer | dismiss", "values": {"option": "…", "text": "…"}, "submitted_by": "alice", "submitted_at": 0, "committed_by": "alice|system:control-panel" },
  "home": { "owner": "<用户 DID>", "session_id": "sysnotify:app", "record_id": "…", "msg_id": "…", "from": "<系统通知发送者 DID>" },
  "deliveries": []
}
```

状态：

| 状态 | `notice` | `input` |
|---|---|---|
| `open` | 还没有任何记录被读 | 任务在等待 |
| `read` | 有记录已读，或被 `ack` | — |
| `answered` | — | 已回答（`result.action = answer`） |
| `dismissed` | 被 `dismiss` | 用户选择了忽略（`result.action = dismiss`） |
| `expired` | 过期 | 过期，任务被撤销 |
| `canceled` | 被发送方撤销 | 任务以其它原因被撤销（`closed_reason` 说明原因） |

`open` 与 `read` 是未结束；其余四个是最终状态。

### 2.3 `notify.list`

参数都可选：`status`（数组）、`kind`、`category`、`agent_did`、`app_id`、`session_id`、`goal_id`、`since_ms`、`cursor`、`limit`。只返回调用方所属用户的通知（系统服务可以用 `to_user` 指定用户）。按创建时间倒序；有更多时返回 `next_cursor`。

### 2.4 `notify.summary`

```json
{ "notify": { "open": 3, "todo": 1, "agent": 1, "app": 1 }, "messages": { "unread": 12 } }
```

- `notify.open` 等于 `notify.list {status: [open]}` 的总数，三个分类之和等于它。
- `messages.unread` 是用户全部会话的未读记录数，不含免打扰的会话（`ui.muted`）、`sysnotify:*` 会话和对方是系统通知发送者的会话，与 Desktop 状态栏的口径一致。
- 只有用户自己在系统页面里（用户会话、token 的 target 是系统服务）和系统服务（必须带 `to_user`）可以调用；App 和 Agent 会被拒绝。

## 3. 投递（不属于契约，可能变化）

- 每条通知在目标用户的分类会话（`sysnotify:todo|agent|app`）里有一条主记录，发送者是“系统通知发送者”（Zone DID）。这三个会话不能打字。
- 来自 Agent 的通知还会按等级另投到用户与该 Agent 已有的会话里（原生或 Telegram）：`quiet` 不另投；`normal` 投到来源会话，没有来源会话时投到这个 Agent 的默认会话，Goal 发的总投默认会话；`timely` 再加默认会话；`urgent` 投到全部会话和默认会话。默认会话总是存在：用户没设过时由系统选定，被删掉之后由下一次用到它的通知或主入口新建。默认会话是 Telegram 会话时，这些通知经 Telegram 到用户。未读只落在用户最可能看的那一处。
- 非 Agent 来源的通知只有主记录（`quiet` 时为已读）。

## 4. 权限

| 调用方 | 能做什么 |
|---|---|
| App 主体 `app:<app>@<user>` | 只能通知 `<user>`；读取、列出 `<user>` 的通知；撤销自己发的通知；`ack` / `dismiss` `<user>` 的 `notice` |
| 用户会话（浏览器中的 App） | 同上，`<user>` 是登录用户 |
| 系统服务 | 可以通知任何用户、指定 `todo`、读取和撤销任何通知 |

RBAC 资源是 `obj://msg-center/notify`（`users`、`admin`、`app`、`frame` 组有读写权限）。回答 `input` 的权限由 TaskMgr 判断：目标用户是任务的 assignee。

### 4.1 应用的通知权限

普通应用要在 AppDoc 的 `permissions` 里声明才能发通知：

```json
{ "scope_path": "msg-center/notify", "required": false, "actions": ["write"], "exp": null }
```

服务端只看 `scope_path` 和 `exp`，`actions` 用于展示。安装时这一项默认批准（`required: false` 时用户可以取消勾选），升级到第一个声明它的版本时也默认批准。之后每个用户在设置里按应用开关；没有设过时等于安装时有没有批准。开关存在 msg-center（该用户的 owner UI state，`session_id = notify-apps`、`state_key = <app_instance_id>`），应用自己改不了。

`notify.send` 的检查：

| 调用方 | 检查 |
|---|---|
| App 主体，或用户会话但 target 是该 App（浏览器中的 App 页面） | 没声明、声明过期或应用已不在，返回 `NOTIFY_NOT_DECLARED`；用户关了，返回 `NOTIFY_DISABLED`（带 `data.app_instance_id`） |
| 系统服务、设备、系统页面里的用户会话 | 不检查 |
| Agent，Agent 构造的 App（AppId 就是本 Zone 某个 Agent 的 AgentId）及其页面 | 不检查 |

读、列出、撤销、`ack`、`dismiss` 不受开关影响。没有声明的旧应用不照顾，发通知会被拒绝。

`notify.list_apps {}` 返回 `{ apps: [{ app_instance_id, app_id, owner_user_id, show_name?, app_icon_url?, installed, declared, enabled, last_sent_at_ms? }] }`：用户能用的、声明了通知的应用，加上给他发过通知的应用（包括已卸载的和现在没声明的，这两种开不了）。`enabled` 表示现在发会不会被接受。`notify.set_app` 返回改后的这一行，没声明的应用返回 `NOTIFY_NOT_DECLARED`。调用方限制与 `notify.summary` 相同。

## 5. 消息数据

主记录与副本的 `content.machine`：`{intent: "buckyos.notify", data: NotifyMessageData}`，其中 `data` 是 `{version: 1, notify_id, kind, category, level, home, source, prompt, task_id?, url, expires_at_ms?}`。`home = true` 是分类会话里的主记录，`false` 是另投到会话里的副本。消息正文是给不认识这种 intent 的客户端（例如 Telegram）看的纯文本，最后一行是处理链接。

`input` 的任务：`schema_id = human.input/v1`，`input = {notify: {notify_id, kind, category, level, source, expires_at_ms, url}, prompt}`，结果是 `{kind: "human", action: "answer" | "dismiss", values: {option?, text?}, submitted_by, submitted_at}`。

## 6. 用法

### 6.1 Rust（App 服务进程）

```rust
use buckyos_api::*;

let runtime = get_buckyos_api_runtime()?;
let msg_center = runtime.get_msg_center_client().await?;

// 告知
let notice = msg_center
    .notify_send(NotifySendReq::notice("alice", "备份完成", "今晚的备份已完成。", "backup:2026-10-11"))
    .await?;

// 提问并等待回答（最多 1 小时）
let mut ask = NotifySendReq::input(
    "alice",
    "是否覆盖旧版本？",
    "目标目录里已有同名文件。",
    vec![HumanPromptOption::new("yes", "覆盖"), HumanPromptOption::new("no", "保留")],
    false,
    "sync:conflict:42",
);
ask.expires_at_ms = Some(now_ms + 3_600_000);
let view = msg_center.notify_send(ask).await?;
let view = runtime.wait_notify(&view.notify_id, now_ms + 3_600_000).await?;
match view.status {
    NotifyStatus::Answered => println!("{:?}", view.result.and_then(|r| r.option().map(str::to_string))),
    _ => println!("没有回答：{}", view.status.as_str()),
}

// 撤销
msg_center.notify_cancel(&view.notify_id, Some("no_longer_needed".into())).await?;
```

### 6.2 TypeScript（websdk）

```ts
import { buckyos, inputPrompt, waitNotify, answerNotify } from 'buckyos'

const msgCenter = buckyos.getMsgCenterClient()
const deadline = Date.now() + 3_600_000
const view = await msgCenter.notifySend({
  to_user: 'alice',
  kind: 'input',
  prompt: inputPrompt('是否覆盖旧版本？', '目标目录里已有同名文件。', [
    { value: 'yes', label: '覆盖' },
    { value: 'no', label: '保留' },
  ]),
  expires_at_ms: deadline,
  idempotency_key: 'sync:conflict:42',
})
// 等到结束或截止时间，返回最后的视图；kevent 可省略（只轮询）
const done = await waitNotify(msgCenter, view.notify_id, deadline, { kevent: buckyos.getKEventClient() })
if (done.status === 'answered') console.log(done.result?.values?.option)
// 用户一侧（例如自定义的处理页面）：返回最终视图，别人先答了就是别人的答案
await answerNotify(msgCenter, buckyos.getTaskManagerClient(), view.notify_id, { option: 'yes' })
// 撤销
await msgCenter.notifyCancel(view.notify_id, 'no_longer_needed')
```

类型与 Rust 同名同字段（snake_case）。`MsgCenterClient` 上的方法：`notifySend(req)`、`notifyGet(id)`、`notifyList(req?)`、`notifyAck(id, onBehalf?)`、`notifyDismiss(id)`、`notifyCancel(id, reason?)`。辅助函数：`inputPrompt(title, message, options, allowText = false)`、`promptOptions(prompt)`、`validateNotifyAnswer(answer, prompt)`（返回错误文本或 `null`）、`notifyAnswerToTaskResult(answer, submittedBy, submittedAtMs)`、`notifyUrl(zoneHost, id)`、`notifyMessageData(msg)`、`commitNotifyAnswer(taskMgr, taskId, answer, submittedBy, nowMs?)`、`waitNotify(msgCenter, id, deadlineMs, { kevent? })`、`answerNotify(msgCenter, taskMgr, id, answer, submittedBy?)`（`submittedBy` 缺省为通知的 `to_user`）。

## 7. 不要这样用

- 不要把“已发出 / 已送达 / 已读”当成“已回答”。`input` 的回答只看任务结果。
- 不要为等待回答写没有截止时间的循环；`wait_notify` 必须给 `deadline`。
- 不要自己另存通知状态：`input` 看任务，`notice` 看 msg-center 的记录。
- 不要用它代替会话消息：通知不会出现在任何对话历史里。
- 不要在收到 `NOTIFY_DISABLED` 后重试：用户关掉了这个应用的通知。
