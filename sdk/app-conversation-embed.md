<!-- source: sdk/zh_CN/app-conversation-embed.md blob: d5249681dab68033205959e1c50257a88340dac1 -->
# Embedding a conversation with an Agent in your app

When an app wants users to talk to an Agent inside its own page, it does not have to write a chat interface: it can embed the system conversation page provided by the Zone in an iframe. This article is for developers of web apps. It covers when this approach fits, the minimum code to write, how to choose the session to open, how to attach content, how the system determines the app's identity, what the app can and cannot get, and ends with the table of protocol messages and a complete example. You should first know the sign-in methods described in [Static web apps](app-static-web.md) and [BuckyOS Runtime](runtime.md).

## When to use it

The typical scenario is "discuss this document with an Agent": the user clicks in an editor, and a conversation with their own Agent (an AI agent with its own DID, run by the system) appears next to it; the app sends the current document as an attachment, and the user then keeps chatting in the box. The built-in text editor, Text Editor, works this way.

What you embed is the page `/embed/conversation` provided by Desktop (the BuckyOS desktop in the browser). It renders the same conversation component that MessageHub (the message center) uses. So answering the Agent's questions, stopping the turn in progress (one round of reasoning in a session), attachments, voice, emoji and Markdown display all come with the system: the app does not implement them and does not need to keep up with system upgrades.

There is another reason for this design: the system conversation page uses the user's own sign-in session under the Zone's root domain, so the token never passes through the app; and the system page does not hand message content to the app either. The app only knows whether the session exists and what the Agent is doing.

When it does not fit: the app needs to interact with the Agent automatically in the background, or needs to read the content of the conversation. There is currently no interface for apps to do this; see "What the app can get" below.

## Minimal usage

The `buckyos/app-frame` entry of the SDK provides `ConversationEmbed`. It only manages one iframe: it builds the iframe's address, completes the handshake, and relays messages.

```ts
import { buckyos } from 'buckyos'
import { ConversationEmbed } from 'buckyos/app-frame'

await buckyos.initBuckyOS('notes.example.bns.did')
const iframe = document.querySelector<HTMLIFrameElement>('#agent')!

const embed = new ConversationEmbed({
  systemOrigin: `${location.protocol}//${buckyos.getZoneHostName()}`,
  frame: () => iframe,
  init: { target: { kind: 'agent' }, theme: 'light', locale: navigator.language, placeholder: 'Ask about this note' },
  onState: (state) => console.log('state', state.status, state.sessionId, state.error),
  onTurn: (mode) => console.log('turn', mode),
  onError: (code) => console.log('error', code),
})
iframe.allow = 'clipboard-write'  // before setting src; lets the Copy button in the conversation page write to the clipboard
iframe.src = embed.url

// Send a message on the user's behalf; calls made before the handshake completes are queued and sent in order afterwards
embed.send({ text: "Let's discuss this note", attachments: [{ kind: 'cyfs-path', path: 'cyfs:///home/alice/notes/plan.md' }] })

embed.update({ theme: 'dark' })   // follow the app's theme and language
embed.dispose()                   // call when removing the iframe
```

- `systemOrigin` is the Zone's root domain, for example `https://test.buckyos.io`. The protocol must match the app page's, so build it with `location.protocol`. Call `getZoneHostName()` after `initBuckyOS()`.
- `init` is handed to the system page during the handshake: `target` decides which session to open (next section); `theme` is `light` or `dark`; `locale` is a language code, and the system page picks a language it supports, falling back to English when nothing matches; `placeholder` is the hint text of the input box, at most 200 characters.
- `allow="clipboard-write"` delegates writing to the clipboard to the system page; set it before `src`. The system page does not read the clipboard, so `clipboard-read` is not needed. Without the delegation, the system page copies text through the browser's older interface; when both are refused, it asks the user to copy by hand.
- The system page fills the height of the iframe. On phones, the input box stays above the soft keyboard when it opens.

## Which session to open: `target`

A session here means a conversation between the user and an Agent in MessageHub; for the Agent, it is a UI session.

| `target` | Which session it opens |
| --- | --- |
| `{ kind: 'agent', agentDid?, memoryMode? }` | The most recent session between the user and this Agent that was created by this app. If there is none yet, an empty session is shown, and the first message (the app's `send`, or one the user sends from the input box) creates it |
| `{ kind: 'session', sessionId }` | The given session, but only if it was created by this app; for any other session it returns `denied`, and for a session that does not exist, `not_found` |

Without `agentDid`, the user's default Agent is used: the first of the user's own Agents that is installed and usable. If the user has no Agent at all, `not_found` is returned. When `agentDid` is given, the system page only checks that it is in DID format, not that it is one of this user's Agents, so you usually leave it out.

`memoryMode` is the session's memory mode, which decides how this session relates to the Agent's long-term memory:

| `memoryMode` | Meaning |
| --- | --- |
| `normal` | An ordinary session: it reads long-term memory, and what is said here is also written to long-term memory |
| `no_write` | It reads long-term memory, but what is said here, and the work created from here, are not written to it |
| `no_read_write` | It neither reads nor writes |

When `memoryMode` is given, only sessions in that mode count; if there is none, a new one is created in that mode. The mode of an existing session is never changed. When it is not given, sessions of any mode created by this app count, and a new session is `normal`.

Once the session exists, the `sessionId` received by `onState` is its ID. The app can store it and later reopen the same session with `{ kind: 'session', sessionId }`. The `agent` form always opens the most recent one, so if you want each document to have its own conversation, save the `sessionId` yourself.

These sessions are ordinary sessions between the user and the Agent. They are stored in the user's own message center, and the user can also see them in MessageHub.

## Sending messages and attachments

`send({ text, attachments })` sends a message on the user's behalf. The message appears in the session, and the user can see it.

- `text` is at most 65536 characters and `attachments` at most 32 items; beyond that, the system page returns `invalid_params`. A message with empty `text` and no attachments is ignored.
- While the system page has not settled on a session yet (the handshake has just completed and it is still loading), messages are queued and sent in order once it is ready. If the target fails (for example `not_found`), queued messages are not sent.
- If sending fails, the app receives a `denied` error.

Attachments are references to Zone content (`TransferableContentRef`). The two forms are handled differently:

| Attachment | How it is sent |
| --- | --- |
| `{ kind: 'object-id', objectId }` | Sent as an attachment of the message, referencing a named object (an immutable object identified by its content hash) |
| `{ kind: 'cyfs-path', path }` | A path does not point to a specific object, so the system page appends it as a line of text after the message body, for example `cyfs:///home/alice/notes/plan.md`. The Agent reads this path with its own permissions |

So with `cyfs-path`, it is the Agent, not the app, that has to read the file: the fact that the app can read the file does not mean the Agent can.

## State, turns and errors

The system page tells the app what is happening through three callbacks:

- `onState`: `loading`, `ready` (with `sessionId` when the session exists), `error` (with `error`; values below).
- `onTurn`: what the session is currently doing.
- `onError`: the reason for an error.

Values of `onTurn`:

| Value | Meaning |
| --- | --- |
| `idle` | Idle |
| `running` | The Agent is handling the first message in line |
| `interrupted` | The Agent restarted partway through |
| `paused` | Paused |
| `answer` | The Agent asked a question and is waiting for the user's answer |

Error codes:

| Error code | When it occurs |
| --- | --- |
| `invalid_params` | `target` is malformed; the content of `send` is malformed or over the limits |
| `not_found` | The user has no usable Agent; the given session does not exist |
| `denied` | The embedder is not a web page of an app in this Zone; the session was not created by this app; sending failed |

In addition, when the system page itself fails to load data, `onState` receives `error: 'unavailable'`, and there is no `onError` in that case.

The app can use this information to adjust its own interface, for example disabling the "discuss" button while the Agent is answering.

## Rules

### Who can embed

The system conversation page only responds to embedders inside the Zone: the embedding page must use the same protocol as the system page, and its domain must be the Zone's domain or one of its subdomains. Other pages get no response at all, not even the start of a handshake. So a page on a local development server (`localhost`) cannot embed it; install the app into the Zone to debug.

On top of that, the embedder must be a web page of some app. Each app instance has a web hostname, and its page address is `<hostname>.<Zone domain>` (see "Access address" in [Static web apps](app-static-web.md)). The system page looks in the list of apps available to the signed-in user for an app that declares this hostname; if none is found, it returns `denied`.

### How the app's identity is determined

The system page derives which app it is from the embedder's origin, and takes its AppId (for example `notes.example.bns.did`). The protocol has no field for the app to state its own identity, and nothing the app writes in the URL or in messages is treated as its identity.

When the first message (sent by the app, or typed by the user in the box) creates the session, the system page records this AppId in the session's UI state (key `ui.source`). From then on, "sessions created by this app" are determined by this mark. The app's own token cannot modify the session's UI state (see the next section), so the app cannot change this mark.

### What messages do not carry

- No tokens or cookies. The system page uses the user's sign-in session under the Zone's root domain; the iframe's address only contains a one-time nonce and the origin of the app page: `<systemOrigin>/embed/conversation#bce=<nonce>&po=<app origin>`.
- The system page does not send message content back to the app, only the session state, the session ID and the turn state.
- Both sides check the source window and the origin of every message they receive, and the handshake also checks the nonce.

## What the app can get

The app knows only three things: whether the session exists (and its ID), what the Agent is doing, and what went wrong.

The app cannot read the session with its own token either. The sign-in token that an app page gets in the browser is, like the token of the app's service, bound to the app instance. When the message center msg-center receives such a token, it checks the permissions of the app as well as those of the user, and the permission policy the system gives to apps has no rule for reading or writing the user's sessions. Listing sessions (`msg.list_sessions`), reading a session's messages (`msg.list_session`), and reading or writing a session's UI state (`ui_session.*`) all return `NoPermission`. For the overall design of users and permissions, see [Permissions and privacy](../doc/permission-and-privacy.md).

So for now, an app has no way to get the content of a conversation. When designing your app, treat the conversation as something between the user and the Agent: the app brings the user into the conversation and attaches the material, and the user decides what to do with the result.

## Known limitations

- The user must have signed in under the Zone's root domain. The app's page signs in under its own domain, which is separate from signing in under the root domain. If there is no sign-in session under the root domain, the iframe shows the Zone's sign-in page, and the app receives no handshake and no state. After the user signs in inside the box, the page returns to the conversation and the handshake completes as usual. The app can tell the user to sign in inside the box when it has received no `onState` for a while, or it can cover or replace the iframe.
- One iframe corresponds to one handshake. The system page only accepts the first `embed.init`; to change the `target`, create a new iframe and a new `ConversationEmbed`.
- With the `agent` form, an app cannot have two sessions with the same memory mode open with the same Agent at the same time: it always opens the most recent one.
- When the user has no usable Agent, all the app gets is `not_found`; it should tell the user to create an Agent first.

## Protocol (`buckyos.conversation-embed` v1)

Without the SDK, you can implement the protocol directly. Each message is an object sent with `postMessage`:

```json
{ "protocol": "buckyos.conversation-embed", "version": 1, "type": "<type>", "payload": { } }
```

The app points the iframe at `<systemOrigin>/embed/conversation#bce=<nonce>&po=<app origin>`. Once the system page has accepted the embedder, it sends `embed.hello` every 250 milliseconds until it receives `embed.init`.

| `type` | Direction | `payload` |
| --- | --- | --- |
| `embed.hello` | System page → app | `{ nonce }`, equal to the nonce in the address |
| `embed.init` | App → system page | `{ nonce, target, theme, locale, placeholder? }` |
| `embed.update` | App → system page | `{ theme?, locale? }` |
| `embed.send` | App → system page | `{ text, attachments? }` |
| `embed.state` | System page → app | `{ status, sessionId?, error? }` |
| `embed.turn` | System page → app | `{ mode }` |
| `embed.error` | System page → app | `{ code }` |

Before it receives `embed.init`, the system page ignores any other message from the app.

## Example

Below is a panel to "discuss the current note with the Agent": clicking the button creates the iframe and sends the note as an attachment; the button is disabled while the Agent is answering.

```ts
import { buckyos } from 'buckyos'
import { ConversationEmbed, type ConversationEmbedTurnMode } from 'buckyos/app-frame'

// buckyos.initBuckyOS() was already called when the page started, and the user is signed in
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
      init: { target: { kind: 'agent', memoryMode: 'no_write' }, theme: 'light', locale: navigator.language, placeholder: 'Ask about this note' },
      onState: (state) => { panel.dataset.status = state.status },
      onTurn: (mode: ConversationEmbedTurnMode) => { button.disabled = mode === 'running' },
      onError: (code) => { if (code === 'not_found') panel.textContent = 'No Agent is available yet.' },
    })
    iframe.src = embed.url
  }
  embed.send({ text: "Let's discuss this note", attachments: [{ kind: 'cyfs-path', path: notePath }] })
}

export function closePanel(panel: HTMLElement) {
  embed?.dispose()
  embed = null
  panel.replaceChildren()
}
```

This uses `no_write`: what is said while discussing the note does not go into the Agent's long-term memory.

More references:

- "Discuss with Agent" in Text Editor: `AgentPanel` in `src/apps/text_editor/src/ui/App.tsx` embeds the conversation next to the editing area and sends the current document as an attachment.
- The Desktop end-to-end test `src/frame/desktop/tests/e2e/pages/conversation-embed.spec.ts`: a fake app page that only sends and receives messages according to the protocol, covering sending messages, answering the Agent's questions, stopping a turn, and refusals.

## Implementation

- `../buckyos-websdk/src/app-frame.ts`: `ConversationEmbed`, `ConversationEmbedHost`, the protocol constants, message validation and limits, `originInZone`
- `../buckyos-websdk/src/content.ts`: `TransferableContentRef` and `isTransferableRef`
- `../buckyos-websdk/tests/conversation_embed.test.ts`: protocol unit tests
- `src/frame/desktop/src/main.tsx`: the `/embed/conversation` route
- `src/frame/desktop/src/components/conversation/embed/ConversationEmbedApp.tsx`: the system conversation page: embedder check, determining the app from the origin, resolving `target`, sending, state and turns
- `src/frame/desktop/src/components/conversation/agentSessions.ts`: the session's `ui.source` mark
- `src/frame/desktop/src/app/messagehub/conversationBackend.ts`: default Agent, session list, sending messages and attachments
- `src/frame/desktop/src/api/app_mgr.ts`: the app list and web hostnames
- `src/frame/desktop/tests/e2e/pages/conversation-embed.spec.ts`: end-to-end test
- `src/apps/text_editor/src/ui/App.tsx`: the `AgentPanel` example
- `src/kernel/buckyos-api/src/msg_center_client.rs`: `SessionMemoryMode`
- `src/kernel/buckyos-api/src/rbac_config.rs`: the permission policy of the `app` role
- `src/frame/msg_center/src/owner_session.rs`: identity and permission checks for reading and writing sessions
