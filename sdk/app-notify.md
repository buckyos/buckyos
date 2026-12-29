<!-- source: sdk/zh_CN/app-notify.md blob: 47098b89a3f6a45da2cebcb64d7661c88c2f4873 -->
# Sending notifications to users

When an app has something to tell the user, or needs the user to make a decision, it can send the user a system notification through the message center msg-center. This article is for app developers. It covers what a notification is, how it differs from an ordinary message, the parameters of `notify.send`, where users see notifications, the permission an app must declare to send them, and how to use them from TypeScript and Rust. After reading it, you should be able to have your app send notifications to its users, ask users questions and get their answers. For how an app signs in and gets a msg-center client, see [BuckyOS Runtime](runtime.md).

## What a notification is

A notification is one matter that msg-center delivers to a Zone user. There are two kinds:

| `kind` | Purpose | Where to look for its status |
| --- | --- | --- |
| `notice` | Tells the user something; no answer needed | The record of this notification in msg-center: read, dismissed |
| `input` | Asks the user a question and waits for the answer | A human task the system creates for it (a task in the task manager service TaskMgr assigned to the user); the answer is the task's result |

Each notification has an ID (starting with `nt-`) and a status. The sender can read the status at any time, wait for the answer, or cancel it.

### How it differs from messages

Ordinary messages in MessageHub (the message center's interface) are conversations between people, Agents and groups; they have context, and the user can reply to them. Notifications are different:

- An app's notifications do not enter any conversation. They appear in "System notifications", where there is no typing: the user can only confirm, dismiss or answer on the notification card.
- A notification has a definite status; the sender can find out whether the user has handled it and how they answered.
- When the same matter is sent with the same idempotency key (`idempotency_key`), the user is not disturbed twice.
- Users can turn notifications off per app.

So notifications suit "things the user needs to know or decide": a backup has finished, a sync hit a conflict and the user has to choose, a task needs the user's confirmation. To let the user discuss something with an Agent, use [Embedding a conversation with an Agent in your app](app-conversation-embed.md).

## Where the user sees them

- "System notifications" in MessageHub. It is split into three sessions by source: "To-do" (`todo`, things that system services assign to the user), "Agent" (`agent`, sent by Agents) and "App notifications" (`app`). All notifications sent by third-party apps are in "App notifications". Each notification is a card showing the app's AppId, `source.operation`, the title and the body; `source.link` is shown as an "Open the related page" link; see [How to write `source.link`](#how-to-write-sourcelink) below. A `notice` card can be dismissed; on an `input` card, the user can choose or type an answer directly.
- Each notification has a link `https://<Zone domain>/messagehub?notify=<notification ID>`, which is the `url` in the returned result; opening it goes to that card. The app can put it in its own pages.
- In the phone layout, there is a bell at the top of the home screen. Its count includes notifications not yet handled (`open`), and tapping it shows the list.
- "Settings → Notifications" lists the apps that have declared that they send notifications, and the user can turn them off one by one.

Exactly where a notification is delivered and whether it counts as unread are decided by the system and may change between versions; apps should not depend on them. Today, a notification sent by an app only puts one record in "App notifications": with `level` `quiet` the record is already read; with the other levels it is unread.

## Sending: `notify.send`

msg-center is a kRPC service mounted at `/kapi/msg-center`. The SDK wraps it already. The request looks like this:

```json
{
  "to_user": "alice",
  "kind": "input",
  "level": "normal",
  "prompt": { "title": "Overwrite the old version?", "message": "A file with the same name already exists in the target folder.", "controls": [] },
  "source": { "operation": "Sync the Photos folder", "link": "/app/sync.example.bns.did/conflicts/42" },
  "expires_at_ms": 1796383000000,
  "idempotency_key": "sync:conflict:42"
}
```

| Field | Required | Description |
| --- | --- | --- |
| `to_user` | Yes | The Zone user ID of the target user. An app can only notify its own user: for an app service, the owner of the instance; in a web page, the signed-in user |
| `kind` | Yes | `notice` or `input` |
| `level` | No | `quiet`, `normal`, `timely`, `urgent`; default `normal`. Says how strongly you would like to reach the user; how this is done is up to the system |
| `prompt` | Yes | Title, body and controls; see below. A title is required; without `title`, `message` is used as the title, and anything beyond 200 characters is cut off |
| `source` | No | Where this notification comes from. Apps usually use `operation` (one sentence saying what it is for) and `link` (the page in the app related to this matter; see [How to write `source.link`](#how-to-write-sourcelink) below). `source.app_id` is filled in by msg-center from the caller's identity; any value the app sets is overwritten |
| `category` | No | Leave it out. msg-center derives it from the caller; an app's notifications are always `app`, and any other value is rejected |
| `expires_at_ms` | No | Deadline (Unix milliseconds). After it passes, a `notice` is archived, an `input`'s task is canceled, and the status becomes `expired`. msg-center checks every 30 seconds. Without it, the notification never expires |
| `idempotency_key` | Yes | Idempotency key. When the same caller sends again with the same key, it gets back the notification created the first time, even if the content differs, and nothing is delivered twice. If sending fails midway, resending with the same key continues from where it stopped |

The format of `prompt` is the same as a human task's question (`HumanTaskPrompt`):

- `notice` needs no controls; leave `controls` empty. If you fill it, it is cleared.
- The convention for `input`: when there are options, put a single-choice control whose `id` is `option`; when the user should type text, put a text box whose `id` is `text`. The SDK's `inputPrompt()` (`input_prompt()` in Rust) generates prompts following this convention. An `input` with empty `controls` gets a text box.

The return value is the view of the notification, `NotifyView`. Its commonly used fields:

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

Statuses:

| Status | `notice` | `input` |
| --- | --- | --- |
| `open` | Not handled yet | Waiting for an answer |
| `read` | The user has read it, or it was acknowledged (`ack`) | Does not occur |
| `answered` | Does not occur | Answered (`result.action` is `answer`) |
| `dismissed` | Dismissed | The user chose to dismiss it (`result.action` is `dismiss`) |
| `expired` | Expired | Expired; the task was canceled |
| `canceled` | Canceled by the sender | The task was canceled for another reason, given in `closed_reason` |

`open` and `read` mean the notification is not finished; the other four are final statuses.

### How to write `source.link`

`source.link` is the page the user goes to with "Open the related page". There are two ways to write it:

| Page | How to write it | Example |
| --- | --- | --- |
| A page of this app that the user should see as themselves | The app's address in the Desktop: `/app/<AppId>`, followed by the path, query parameters and `#` fragment on the app's site | `/app/sync.example.bns.did/conflicts/42`; the site's home page with parameters, `/?daily=42`, is written `/app/sync.example.bns.did?daily=42` |
| A public page, or another website | A full `http://` or `https://` address | `https://example.com/help` |

When the user opens a link of the first kind, the system handles it the way the desktop opens an app: it first uses the desktop session to set up a session for the app, then goes to that page, keeping the path, query parameters and fragment as they are. On a computer the app opens in a window of the desktop; in a phone browser it opens in a new tab or inside the desktop, as the app declares. When the user has no access or the app is not running, the user sees the system's explanation, not the app's sign-in page. This form contains no Zone domain, so an app service can also use it when it sends notifications in the background.

The full address of the app's site (`https://<app host name>.<Zone domain>/…`, which in the app's web page is `${location.origin}/…`) can be used too: MessageHub recognizes the sites of installed apps and also sets up the session first. The difference is outside MessageHub: when this address is copied elsewhere and opened directly, the app asks the user to sign in again if the browser has no session for the app; `/app/<AppId>…` sets up the session first wherever it is opened. BuckyOS 0.7.1 and earlier open the full address of an app's site as an ordinary link, without setting up a session.

Also:

- Do not put a session, token or authorization code in the link. The system sets up the session when the page is opened; the same user's other apps can read the notification too.
- The link must not contain backslashes or control characters and must not start with `//`; the part after `/app/<AppId>` can be at most 4096 characters long. Protocols other than `http` and `https` are not shown as a link.

## Reading, waiting and canceling

| Method | Effect |
| --- | --- |
| `notify.get {notify_id}` | Reads the current status of a notification |
| `notify.list {…}` | Lists the user's notifications, newest first. Optional filters are `status` (an array), `kind`, `category`, `app_id`, `agent_did`, `session_id`, `goal_id`, `since_ms`; paging uses `limit` (default 50, at most 200) and the returned `next_cursor` |
| `notify.cancel {notify_id, reason?}` | Cancels a notification you sent. An `input`'s task ends as canceled; a notification that has already finished stays as it is |
| `notify.ack {notify_id}` | Marks a `notice` as read |
| `notify.dismiss {notify_id}` | Dismisses a `notice` |

An `input` cannot be `ack`ed or `dismiss`ed. Its answer is the task result submitted to TaskMgr, and the first submission wins. When the user answers on the card, this is how the answer is submitted.

Waiting for an answer needs a deadline: the SDK's `waitNotify()` (`runtime.wait_notify()` in Rust) reads the status once, then polls every 0.5 seconds, doubling each time up to 30 seconds, and returns the last view when the notification finishes or the deadline passes. If you give it a kevent (kernel event notification) client, it wakes up early as soon as the task changes.

The other three methods, `notify.summary` (badge counts), `notify.list_apps` and `notify.set_app` (per-app switches), are only for the system's own pages; an app that calls them gets `NoPermission`.

## The app's notification permission

### Declaration

To send notifications, an app must declare the following entry in `permissions` in `app.json`:

```json
{ "scope_path": "msg-center/notify", "required": false, "actions": ["write"], "exp": null }
```

The server only looks at `scope_path` and `exp` (the expiry time; `null` means always valid). For the rest of `app.json`, see [Static web apps](app-static-web.md).

- At installation, this entry is approved by default, even if `required` is `false`. When installing from the desktop, the user sees "Send you notifications" in the permission list and can uncheck it.
- When upgrading to the first version that declares it, it is also approved by default, with no new confirmation.
- After installation, the user turns it on and off per app in "Settings → Notifications". As long as the user has not touched the switch, whether it was approved at installation applies. The switch is stored in msg-center, and the app cannot change it itself.

### Checks when sending

When an app (an app service, or an app page opened in the browser) calls `notify.send`:

| Situation | Result |
| --- | --- |
| Not declared, the declaration has expired, or the app no longer exists | Error code `NOTIFY_NOT_DECLARED` |
| The user has turned off notifications for this app | Error code `NOTIFY_DISABLED`; `data.app_instance_id` is the app instance ID |
| Notifying another user | `NoPermission` |

Reading, listing, canceling, `ack` and `dismiss` are not affected by the switch. When you get `NOTIFY_DISABLED`, do not retry: it is the user's choice. If needed, tell the user in your app's own interface that notifications are off.

### The app acts on notifications as the user

An app reads and handles notifications with the identity of the user it belongs to:

- the app can read and list all of this user's notifications, not only its own, but also those sent by other apps and by Agents;
- it can acknowledge or dismiss any `notice` of this user;
- it can only cancel notifications it sent itself;
- it can submit the answer of an `input` to TaskMgr.

So `result.committed_by` matters: it records who submitted the answer, in the format `<user>|<source>`. When the user answers on the card in MessageHub, it is `<user>|system:control-panel`; when the app submits itself, it is `<user>|app:<app instance ID>`. For the system's identity and permission model, see [Permissions and privacy](../doc/permission-and-privacy.md).

## Usage

### TypeScript

App pages in the browser, and script host apps written in Node.js or Deno, all use the SDK's `MsgCenterClient`. Here is an example in a web page:

```ts
import { buckyos, inputPrompt, waitNotify, NOTIFY_ERR_DISABLED } from 'buckyos'

await buckyos.initBuckyOS('sync.example.bns.did')
const account = await buckyos.getAccountInfo()
if (!account) throw new Error('not signed in')
const msgCenter = buckyos.getMsgCenterClient()

// Tell the user something
try {
  await msgCenter.notifySend({
    to_user: account.user_id,
    kind: 'notice',
    prompt: { title: 'Sync complete', message: 'The Photos folder has been synced.' },
    source: { operation: 'Sync the Photos folder', link: '/app/sync.example.bns.did/history' },
    idempotency_key: 'sync:done:2026-12-04',
  })
} catch (error) {
  if ((error as { code?: string }).code === NOTIFY_ERR_DISABLED) console.info('The user turned off notifications for this app')
  else throw error
}

// Ask the user a question and wait at most 1 hour
const deadline = Date.now() + 3_600_000
const view = await msgCenter.notifySend({
  to_user: account.user_id,
  kind: 'input',
  prompt: inputPrompt('Overwrite the old version?', 'A file with the same name already exists in the target folder.', [
    { value: 'yes', label: 'Overwrite' },
    { value: 'no', label: 'Keep' },
  ]),
  expires_at_ms: deadline,
  idempotency_key: 'sync:conflict:42',
})
const done = await waitNotify(msgCenter, view.notify_id, deadline, { kevent: buckyos.getKEventClient() })
if (done.status === 'answered') {
  console.log('The user chose', done.result?.values?.option)
} else {
  await msgCenter.notifyCancel(view.notify_id, 'no_longer_needed')
}
```

The types have the same names and fields as in Rust (snake_case). The methods on `MsgCenterClient` are `notifySend`, `notifyGet`, `notifyList`, `notifyAck`, `notifyDismiss` and `notifyCancel`. Common helper functions:

- `inputPrompt(title, message, options, allowText = false)`: builds an `input` question following the convention;
- `waitNotify(msgCenter, notifyId, deadlineMs, { kevent? })`: waits until the notification finishes or the deadline passes;
- `isNotifyClosed(status)`: whether a status is final;
- `promptOptions(prompt)`, `validateNotifyAnswer(answer, prompt)`, `answerNotify(msgCenter, taskMgr, notifyId, answer)`: for system pages that build their own answer interface; ordinary apps usually do not need them;
- the constants `NOTIFY_ERR_NOT_DECLARED` and `NOTIFY_ERR_DISABLED`.

### Rust

In an app service process, after the Runtime is initialized and signed in (see [BuckyOS Runtime](runtime.md)):

```rust
use buckyos_api::*;

async fn ask_owner(owner: &str, now_ms: u64) -> std::result::Result<(), RPCErrors> {
    let runtime = get_buckyos_api_runtime()?;
    let msg_center = runtime.get_msg_center_client().await?;

    // Tell the user something
    let notice = NotifySendReq::notice(owner, "Sync complete", "The Photos folder has been synced.", "sync:done:2026-12-04");
    match msg_center.notify_send(notice).await {
        Err(e) if e.detail().is_some_and(|d| d.code == NOTIFY_ERR_DISABLED) => {
            println!("The user turned off notifications for this app");
        }
        other => {
            other?;
        }
    }

    // Ask the user a question and wait at most 1 hour
    let deadline = now_ms + 3_600_000;
    let mut ask = NotifySendReq::input(
        owner,
        "Overwrite the old version?",
        "A file with the same name already exists in the target folder.",
        vec![HumanPromptOption::new("yes", "Overwrite"), HumanPromptOption::new("no", "Keep")],
        false,
        "sync:conflict:42",
    );
    ask.expires_at_ms = Some(deadline);
    let view = msg_center.notify_send(ask).await?;
    let view = runtime.wait_notify(&view.notify_id, deadline).await?;
    if view.status == NotifyStatus::Answered {
        let option = view.result.as_ref().and_then(|r| r.option());
        println!("The user chose {:?}", option);
    } else {
        msg_center
            .notify_cancel(&view.notify_id, Some("no_longer_needed".to_string()))
            .await?;
    }
    Ok(())
}
```

For an app service, `owner` is the owner of the instance, that is, the environment variable `BUCKYOS_OWNER_USER_ID`. Rust also has `input_prompt()`, `prompt_options()`, `NotifyAnswer` and `runtime.answer_notify()`, with the same meaning as the TypeScript functions of the same names.

## What not to do

- Do not take "sent" or "read" as "answered". The answer to an `input` is only given by `status` and `result`.
- Do not write wait loops without a deadline. Always give `waitNotify` / `wait_notify` a deadline, preferably the same as `expires_at_ms`.
- Do not keep your own copy of a notification's status; query it with `notify.get` when needed.
- Do not use notifications instead of conversations. An app's notifications do not appear in any conversation history.
- Do not use a new idempotency key each time for the same matter; the user would get many duplicate notifications.
- Do not put content in notifications that only your app should see. Other apps of the same user can also read these notifications.
- Do not retry after getting `NOTIFY_DISABLED`.

## Implementation

- `src/kernel/buckyos-api/src/msg_notify.rs`: requests, views, statuses, error codes, `NotifySendReq::notice` / `input`, `input_prompt`
- `src/kernel/buckyos-api/src/msg_center_client.rs`: Rust client methods such as `notify_send`
- `src/kernel/buckyos-api/src/runtime.rs`: `wait_notify`, `answer_notify`
- `src/kernel/buckyos-api/src/taskdata.rs`: `HumanTaskPrompt`, `HumanPromptOption`
- `src/kernel/buckyos-api/src/permission.rs`: `APP_PERMISSION_NOTIFY` (`msg-center/notify`)
- `src/kernel/buckyos-api/src/rbac_config.rs`: the permission policy for `obj://msg-center/notify`
- `src/frame/msg_center/src/notify.rs`: the implementation of `notify.*`: caller identity, sending, delivery, status, expiry checks
- `src/frame/msg_center/src/notify_apps.rs`: the apps' declaration check and the user's switches
- `src/frame/control_panel/src/app_install_planner.rs`: approving the notification permission by default at installation and upgrade
- `src/frame/control_panel/src/app_installer.rs`: no new confirmation for the notification permission on upgrade
- `../buckyos-websdk/src/msg_center_client.ts`: TypeScript methods such as `notifySend`, `inputPrompt`, `waitNotify`, `answerNotify`
- `src/frame/desktop/src/app/messagehub/notify/`: the notification cards in MessageHub
- `src/frame/desktop/src/desktop/tray/TrayButtons.tsx`: the notification bell in the phone layout
- `src/frame/desktop/src/app/settings/pages/NotificationsPage.tsx`: "Settings → Notifications"

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [System Notify: the interface for apps to notify users](<../design/message_hub/System Notify.md>)
- [Message Center](<../design/message_hub/Message Center.md>)
