<!-- source: sdk/zh_CN/app-self-host-group.md blob: 8143d048caea292f13ab0f17d371063de1b945cb -->
# Self-host group extensions

A self-host group is a group hosted by the group owner's Zone. BuckyOS apps can add business capabilities to such groups: create a "support group" or a "course group" from configuration, embed the app's own pages in the group, let the app make business decisions when someone joins, posts or reads messages, send and receive group messages through the app's own interface, and let the app issue login credentials for its own external customers to bring them into a conversation in the group. This article is for third-party developers who want to build businesses such as customer support, communities or courses as groups. It first explains what a self-host group is and what extensions can do, then follows the development flow through how to write each kind of extension, its permissions and how to debug it.

Extensions usually need a backend. Before reading, it helps to know how to write a [script host app](app-script-host.md), and how an app gets its identity and calls system services ([BuckyOS Runtime](runtime.md)).

## What a self-host group is

A self-host group is a standard group with its own group DID, hosted by the message service msg-center on the group owner's Zone (a group of devices the user owns). The group DID sits under the name of the group owner's Zone and uses the same method as the Zone's DID: for example, when the Zone is `did:web:test.buckyos.io`, the group DID is `did:web:<group identifier>.test.buckyos.io`.

A few basic facts determine how extensions are designed:

- The group owner's Zone is the only authority. The member list, conversations, message order and permission decisions are all handled in the msg-center of the group owner's Zone. Members from other Zones can also join and send and receive messages, but the rules are enforced only on the group owner's side.
- Trust means "the group owner decides". Messages are not end-to-end encrypted, and the group owner can read every conversation in the group. Extensions do not change this: they are business logic that the group owner adds to their own group.
- MessageHub (the messaging app in Desktop, for private chats, group chats and notifications) is the default client. The panels, announcements and so on that an extension declares are displayed by MessageHub.
- The group's data (configuration, members, messages) is kept by msg-center. The app's own business data (tickets, account mappings, data used by hooks) is kept and backed up by the app itself.

Conversations in a group are divided into several group sessions (Session, `session_id` in the interfaces). To keep them apart from Agent Sessions and login sessions, this article always says "group session":

- Default group session: the group's main chat, which all members are in; its `session_id` is empty.
- Named group session: a separate conversation opened in the group, for example a ticket or a lesson. It has its own member scope and rules, and can be created from a template.
- Guest: a person who takes part only in a named group session and is not a group member, for example an external customer.

Members have three roles: `owner`, `admin` and `member`. Each role has a set of capabilities, such as `group.update_config` (change the configuration), `session.create` (create group sessions) and `session.post` (post). `owner` has all capabilities; `admin` has by default all capabilities except `group.update_role` and `group.read_all` (read all group sessions); `member` has only `session.post` and `session.read` by default.

## What extensions can do

| Extension mechanism | What it does | Where the code runs |
| --- | --- | --- |
| Group configuration | Writes the templates, rules, announcement, limits, panels and hooks all at once when the group is created, then changes them by revision | The app calls msg-center |
| Panels | Embeds one of the app's pages in the group session details in MessageHub | The app's own subdomain, opened in an iframe |
| Business hooks | When someone joins, posts or reads messages, the group owner's Zone calls back the app's HTTP service, and the app decides whether to allow or deny | The app's HTTP service |
| Custom client | The app's own pages read and write group messages directly, and access to the group can be restricted to them | The app's pages |
| Customer sign-in | The app issues login credentials for its own external customers, letting them enter a given group session | The app's backend calls control-panel |

These can be combined. A typical support group: configuration creates the group and a ticket template, a panel shows a ticket summary, hooks implement a join allowlist and message filtering, and customer sign-in gives each customer a personal link.

Extensions cannot get around the rules of the group owner's Zone: every declaration is validated by msg-center when written, and hooks can by default only tighten permissions (for the exception, see "Business hooks").

## Preparation

The app must be installed in the group owner's Zone. Panels must be served from an app subdomain in the group owner's Zone, and customer sign-in uses the app's own service identity. The usual approach is to write a script host app with a backend, with both pages and backend under its subdomain.

All group interfaces are kRPC methods of msg-center, at `/kapi/msg-center`. The TypeScript SDK has no dedicated wrappers for the group interfaces; call them with the generic kRPC client, for example `buckyos.getServiceRpcClient('msg-center').call('group.create', {...})`. There are two kinds of callers:

- App pages under their own subdomain call with the current user's login session. The actor in the group is that user.
- The app's backend calls with its own service identity (through this node's NodeGateway; see [BuckyOS Runtime](runtime.md)). The actor in the group is the owner of the app instance, and the client is this app.

In both cases, the group knows which app the request comes from: the app identifier in the session token is what `allowed_clients` checks against in "Custom client".

The actor is determined by the session token and cannot be specified in the parameters (passing `actor_did` is rejected with the reason `actor-is-derived-from-authentication`). Regular users, administrators and apps all have permission to create groups; whoever calls `group.create` becomes the group owner.

Write operations can carry an `idempotency_key`: the same actor retrying with the same key gets the result of the first attempt; the same key with a different request is rejected (`idempotency-key-reused`). `group.create` and `group.apply_config` require one (without it: `idempotency-key-required`).

## Group configuration

### Creating a group

`group.create` creates the group, its configuration and its initial named group sessions in one call:

```json
{
  "idempotency_key": "support-2026-001",
  "group_id": "support",
  "profile": { "name": "Support group" },
  "configuration": { "...": "see below" },
  "sessions": [{ "session_id": "tickets", "template": "support", "title": "Tickets" }]
}
```

- `group_id` is optional and is the identifier in the group DID: 1 to 63 lowercase letters, digits or `-`, not starting or ending with `-`. If omitted, one is generated at random. You can also specify an independent DID with `group_did`; in that case, that DID's document must have the caller as `controller`, this Zone as `host`, and `group` as `entity_type`.
- Each item of `sessions` can carry `session_id`, `template`, `membership`, `rule_overrides` and `title` (at most 64 characters). There is also `invitations`, to invite members at the same time.
- It returns `group_did`, the configuration revision `revision`, and the newly generated hook secrets `hook_secrets` (see "Business hooks").

A complete configuration you can copy is `supportGroupConfig` in `test/test_msg_center/group_ext_sample/common.ts`.

### Structure of the configuration

| Key | Meaning |
| --- | --- |
| `schema_version` | Always `1` |
| `required_features` | The features this configuration depends on. Possible values: `sessions`, `session_guests`, `message_relations`, `read_markers`, `hooks`, `allowed_clients`, `panels`. A value the host does not recognize makes the write fail (`unsupported-required-feature:<value>`), so that the configuration is never partly applied on a system that does not support it |
| `profile` | Group profile, such as `name` |
| `membership` | How to join, `join_policy` (`invite_only`, `request_and_approve`, `open`; default `invite_only`); who can see the member list, `member_list_visibility` (`members`, `admins_only`, `public`; default `members`); the public guest entry `guest_entry` |
| `roles` | The capability set of each role |
| `default_session` | The rules of the default group session |
| `session_templates` | Templates for named group sessions: `{ "<template name>": { "membership": ..., "rules": ... } }` |
| `limits` | Limits |
| `display` | Group-level display information |
| `access` | Which clients may access the group (see "Custom client") |
| `extensions.panels` | Panel declarations (see "Panels") |

Rules of a group session (`default_session` and the `rules` of templates):

| Key | Meaning |
| --- | --- |
| `post`, `react` | Who can post and who can react: `"all_participants"` (default), `{"only": [...]}` (a subset of `owner`, `admin`, `member`, `guest`), `"nobody"` |
| `history` | `from_join` (default, only messages after joining) or `all` |
| `history_before_join` | With `from_join`, how many of the latest messages before joining a new participant can still see; default 32 |
| `allow_guests` | Whether guests are allowed; default no |
| `edit` | `edit_window_ms`, `recall_window_ms`: how long after sending a message can be edited or recalled |
| `receipts` | Read receipts: `hidden` (default), `count`, `readers` |
| `slow_mode_ms` | Slow mode interval |
| `hooks` | Business hook bindings |
| `panels` | IDs of additional panels to show in this group session |
| `display` | Session-level display information, overriding group-level items of the same name |

A template's `membership` decides the member scope of a named group session: `"inherit"` (all group members, default), `{"roles": ["owner", "admin"]}` (members with these roles), `"explicit"` (added one by one). Only named group sessions can allow guests, and their member scope cannot be `inherit`; otherwise the write is rejected (`guests-require-named-restricted-session`).

How rules take effect:

- `default_session` applies only to the default group session, and to group-level join hooks.
- A named group session uses its template's rules, overlaid with the session's own overrides (`rule_overrides` when the session is created or in `group.update_session`). A group session without a template uses the built-in default rules plus the overrides.

Content of `display`: `announcement` (the announcement, at most 4096 characters), `links` (at most 32, `https` links, titles at most 128 characters), `files` (at most 32, `{ "title", "obj_id" }`), `featured_members` (at most 32 member DIDs).

The defaults of `limits` are also the maximums: `max_members` 500, `max_sessions` 10000, `max_guests_per_session` 20, `max_message_bytes` 65536, `receipts_max_members` 100, `max_panels` 8. The posting rate is at most `messages_per_window` messages per person every `rate_window_ms` milliseconds, by default 20 every 10000 milliseconds (Agents use `agent_messages_per_window`, default 10). The configuration can only tighten these: counts can only be lowered and `rate_window_ms` can only be raised; violations give `invalid-group-limits`.

### Changing the configuration

`group.apply_config` changes the configuration with a JSON Merge Patch:

```json
{
  "group_did": "did:web:support.test.buckyos.io",
  "expected_revision": "<current revision>",
  "idempotency_key": "set-announcement-1",
  "patch": { "display": { "announcement": "Service paused during the Spring Festival" } }
}
```

- It requires the `group.update_config` capability, and `expected_revision` must be the current revision; otherwise it is rejected (`revision-conflict:<current revision>`). This way, two managers changing the configuration at the same time do not overwrite each other.
- The whole configuration is validated again after merging, and the rules of existing group sessions must also pass validation again; limits below the current usage are rejected (`limits-below-current-usage`).
- It returns the new `revision`; if this write added new hooks, it also returns `hook_secrets`.

To read, use `group.get_config` (the whole configuration) and `group.list_sessions` (the `panels`, `display` and `rules` actually in effect for each group session). Neither returns hook secrets.

## Panels

A panel is an app page that MessageHub shows in the group session details, for example a ticket summary or course progress.

### Declaration

Declare panels in `extensions.panels`:

```json
{
  "extensions": {
    "panels": [
      { "id": "tickets", "title": "Tickets", "entry_url": "https://crm.test.buckyos.io/panel/", "scope": "group" },
      { "id": "sla", "title": "SLA", "entry_url": "https://crm.test.buckyos.io/panel/?view=sla", "scope": { "sessions": ["tickets"] } }
    ]
  }
}
```

- `id`: lowercase letters, digits and `-`, 1 to 63 characters, unique within the group.
- `title`: 1 to 64 characters.
- `entry_url`: must be `https`, with no user name, password or `#` fragment; the host must be an app subdomain in the group owner's Zone, that is `<app>.<Zone domain>` or `<app>-<Zone domain>`. Otherwise the write is rejected (`invalid-panel-decl:untrusted-origin:<id>`).
- `scope`: `"group"` (default) shows the panel in all group sessions; `{ "sessions": [...] }` shows it only in the listed group sessions. The `panels` in group session rules can also add panels to group sessions by template.

### What the page receives

MessageHub opens the panel in an iframe whose `sandbox` is `allow-scripts allow-same-origin allow-forms`, and appends query parameters to the URL:

| Parameter | Meaning |
| --- | --- |
| `group_did` | The group DID |
| `session_id` | The ID of the named group session; absent for the default group session |
| `session` | The canonical address of the group session |
| `locale` | The current interface language |

MessageHub does not pass the viewer's token, DID or cookies to the panel. The panel page calls `/kapi/msg-center` with the login session under its own subdomain, for example `group.list_messages` to count tickets, and msg-center decides what it can read based on that session's identity.

A few limits:

- The `sandbox` has no `allow-popups` or `allow-top-navigation`: the panel cannot open new windows or navigate the outer page. When the viewer has never logged in to the app, the panel can only ask them to open the app on its own and log in first.
- When the service entry of the panel's address does not allow guests, requests without this app's login cookie are redirected by the gateway to the Zone's login page.
- The gateway does not add `X-Frame-Options` or CSP `frame-ancestors` to the app's responses. Do not add headers that forbid embedding to the panel page yourself either, or it will not show in MessageHub.

A panel error does not affect the group session itself: MessageHub first probes whether the address is reachable, and if the panel has not finished loading within 10 seconds, it shows "This panel is unavailable." and a Retry button; when the address is not a trusted origin, it only shows a warning and does not load it. On phones, an opened panel fills the whole page.

## Business hooks

Hooks let the app take part in permission decisions: at a given point, the group owner's Zone signs a request and sends it to the app's HTTP service, and the app answers allow or deny.

### Binding

Write it in `hooks` in the group session rules:

```json
{ "point": "post", "service": "https://crm.test.buckyos.io/hook", "may_grant": true, "on_unavailable": "deny", "timeout_ms": 2000 }
```

| Key | Meaning |
| --- | --- |
| `point` | The point: `join` (joining the group, or a guest entering a group session), `post` (posting), `read` (reading messages) |
| `service` | The callback address, `http` or `https`, with no user name or password |
| `on_unavailable` | What to do when the service is unavailable: `deny` (deny) or `native_only` (ignore this hook and decide by the group's own rules) |
| `timeout_ms` | Timeout, 1 to 30000 milliseconds |
| `may_grant` | Only for `post`: when `true`, the hook allowing a post can let someone post who otherwise has no right to |
| `result_ttl_ms` | Only effective for `read`: how long an allow result is cached, so that not every read calls back |

The callback is sent by msg-center, so the address must be reachable from the node in the group owner's Zone that runs msg-center; msg-center does not follow redirects. When the hook service is under the app's subdomain, its service entry must allow guests (`allow_guest: true`): otherwise the gateway redirects callbacks without a login cookie to the login page, and the hook counts as unavailable. Whether a request is genuine is guaranteed by the signature below.

When it is called:

- `join`: when a member joins the group (accepting an invitation, being approved, open joining), the `default_session` hooks are used; when a guest enters a named group session (accepting a group session invitation, submitting a request through the public guest entry), that group session's hooks are used.
- `post`: every message posted to a group session.
- `read`: reading a group session's messages, changes and the group session list, and updating the read position.

When several hooks are bound to the same point, they are called in order: if any one denies, the operation is rejected (`hook-denied`); if any one is unavailable and its `on_unavailable` is `deny`, the operation is rejected (`hook-unavailable`). A hook can only allow what the group's own rules allow; the only exception is `may_grant` for `post`. For a group session with a `may_grant` post hook bound, `group.check_access { group_did, session_id, action: "session.post" }` returns `"allowed": "hook_dependent"`; whether the post actually goes through is decided by the result of submitting it.

A few behaviors to know:

- When a post is denied by a hook, `msg.post_send` returns normally with `ok: false` and `reason: "hook-denied"`; when the hook is unavailable, the call itself fails with `hook-unavailable`, and the caller can retry.
- `group.list_sessions` and `group.changes` filter out the content of group sessions whose read hook denies or is unavailable: the call succeeds but the list is incomplete. Reading that group session directly returns an error.
- Hooks are called synchronously inside the database transaction of the write operation, and other writes queue while it waits (on the default SQLite storage, all of msg-center's writes). Hooks should only make quick eligibility decisions with short timeouts; do not run long tasks in them.

### Request and signature

The request is a `POST` with `Content-Type: application/json`, and the body is:

```json
{ "operation": "post", "actor": "<actor DID>", "group_did": "...", "group_host": "<DID of the group owner's Zone>", "session_id": "tickets", "msg": { "...": "the message object for posts, null at other points" } }
```

For the default group session and for group-level joins, `session_id` is `null`. The app answers HTTP 2xx with `{"decision": "allow"}` or `{"decision": "deny"}`. A non-2xx status, a timeout, a body that cannot be parsed, or a missing `decision` all count as unavailable. The request carries no msg-center service token.

Each request carries two headers:

- `X-BuckyOS-Hook-Timestamp`: Unix time in seconds;
- `X-BuckyOS-Hook-Signature`: HMAC-SHA256 in lowercase hex, whose key is this binding's secret (as UTF-8 bytes) and whose message is `"<timestamp>." + raw body`.

The app must verify the signature before processing: reject if the time differs from the local clock by more than 300 seconds, and reject if the signature does not match. Deno verification code is `verifyHookRequest` in `test/test_msg_center/group_ext_sample/common.ts`; it does not depend on any BuckyOS runtime. In Rust, use `buckyos_api::verify_group_hook_signature`.

### Secrets

The secret is generated by the group owner's Zone when the binding is written (a 43-character base64url string), and appears only once, in the response to that write: the results of `group.create`, `group.apply_config`, `group.create_session` and `group.update_session` contain `hook_secrets`, each item being `{ "scope", "index", "secret" }`. `scope` is `default_session`, `template:<template name>` or `session:<group session id>`, and `index` is the position of the binding in the `hooks` array. After that no interface can read it, so the app must keep it itself (do not write it to logs or commit it to a code repository).

To change a secret, use `group.rotate_hook_secret { group_did, session_id, index }`, which returns the new `revision` and `secret`. Omitting `session_id` means a hook of the default group session; when a group session does not override `hooks` itself, the secret changed is the one on its template, and all group sessions using that template change together. After the change, requests signed with the old secret no longer verify, and the service is treated as "unavailable", so hand the new secret to the hook service quickly.

## Custom client

An app can build a complete group client with its own pages, without depending on MessageHub. The interfaces used:

| Interface | Purpose |
| --- | --- |
| `group.list_by_member` | The groups the current user is in, and the group and group session invitations they have received |
| `group.list_sessions` | The group sessions in a group, with the panels, display information and rules in effect for each |
| `group.list_messages { group_did, session_id, after_seq, limit }` | Lists messages page by page by sequence number (sequence numbers and object IDs); with `with_object: true` it also returns the message objects |
| `group.changes` | Incremental changes |
| `group.update_read_marker { group_did, session_id, last_read_seq }` | Updates the read position |
| `msg.post_send` | Sends a message: the message object's `kind` is `group_msg`, the `to` list holds the group DID, and `to_session` is the group session id |

MessageHub's guest page is written with these interfaces; its code, in `src/frame/desktop/src/app/messagehub/guest/` and `src/frame/desktop/src/app/messagehub/datamodel/sessionApi.ts`, can serve as a reference.

If you want the group to be accessible only through your app, set `access`:

```json
{ "access": { "allowed_clients": { "only": ["<your AppId>"] }, "allow_unverified_remote": false } }
```

- `allowed_clients` defaults to `"any"`. Once set to `{"only": [...]}`, only calls whose session token carries an app identifier in the list are accepted; others are rejected (`client-not-allowed`). For both the login session of the app's pages and the service identity of the app's backend, the app identifier is this app's AppId, for example `buckyos-systest.buckyos.bns.did`; MessageHub in Desktop uses `control-panel`.
- This restriction applies to the group owner too, including changing the configuration and deleting the group. If `control-panel` is not listed, the group owner can no longer open, change or delete the group in Desktop either, and can only act through the listed apps.
- When members from other Zones access the group through cross-Zone calls, the group owner's Zone cannot verify which client they use. `allow_unverified_remote` set to `true` allows such calls; `false` (the default) rejects them.

## External customers: guests and customer sign-in

### Guests entering a group session

External customers take part in a named group session as guests, without being added to the group's member list. There are two ways:

- Invitation by a group member: `group.invite_session_guest { group_did, session_id, member_did }`, which the invitee accepts with `group.accept_session_invitation`.
- Public guest entry: configure `membership.guest_entry`, for example `{ "session_template": "support", "max_open_per_guest": 3, "auth_methods": { "password": true } }`. A guest applies through `group.submit_guest_request` (with a `request_id`; submitting again gets the same group session), and the system creates a new group session for them from the template. Each person can have at most `max_open_per_guest` (1 to 20) open at the same time. The template used by the entry must allow guests, and its member scope cannot be `inherit`. `auth_methods` decides which methods guests can log in with (`oauth`, `password`, `self_register`, `did_login`); all are off by default, and anonymous guests are not accepted.

MessageHub provides a guest page `/messagehub/guest?group=<group DID>&session=<group session id>`, where guests take part in the group session after logging in.

### Customer sign-in

If the customer is already a user of your app (with your own account system), the app can issue login credentials for them directly, so they do not have to register again:

1. The owner of the app instance turns on the "Customer sign-in by this App" switch on the app's details page in Desktop (the interface is control-panel's `apps.app_login.set { app_instance_id, enabled }`, and only the owner can change it). It is off by default; while off, issuing is rejected with the reason `zone_method_disabled` and the detail `app_login_disabled`. Turning the switch off ends all login sessions this app has signed in.
2. The app's backend calls control-panel's `user.app_login.issue` with its own service identity:

   | Parameter | Meaning |
   | --- | --- |
   | `kind` | `code` (default, a one-time login code valid for 10 minutes) or `link` (a customer link valid for 48 hours; requires `resource`) |
   | `external_account_id` | The customer's identifier in your system, 1 to 256 characters; the system keeps only its digest. The same identifier always maps to the same Limited account, created at the first issue |
   | `show_name` | The display name when a new account is created |
   | `resource` | The group session to invite them into: `{ "kind": "group_session", "group_did", "session_id", "title" }`, invited in the name of the app's owner |
   | `return_path` | Where to go after login; must be a path starting with `/` |

   Limited is the account type with the fewest permissions; its login session is a restricted session, which can only call methods that are explicitly opened. See [Permissions and privacy](../doc/permission-and-privacy.md#restricted-sessions). Each app instance can issue at most 60 times per minute.
3. Hand the credentials to the customer:
   - Login code: on the app's own page, call `auth.app_login.exchange { code, nonce, return_path }` (no login needed; at most 30 times per minute per source address), get the `callback_url` and redirect to it; this completes the login and returns to `return_path` under the app's subdomain. Retrying with the same `nonce` gives the same result; redeeming an already used code with a different `nonce` is rejected.
   - Customer link: of the form `https://<Zone domain>/sso/invite/<id>#s=<secret>`, opened on the Zone root domain; `return_path` is a path under the Zone root domain (for example the guest page). The customer can keep entering through the link until it expires; once the customer has set a password, opening the link again asks for the password.

The TypeScript SDK provides matching functions: `issueAppLoginCode` and `issueAppCustomerLink` for the backend, and `loginByAppAccessToken` or `completeAppAccessTokenLogin` (redeem and redirect) for pages.

## Examples

- The support group case in `src/apps/sys_test/` (the built-in `buckyos-systest` app): the `support_group` card on its page creates a group (the `support` template, a named group session, a group announcement, and the app's `GET /support/panel` declared as a panel), and the backend generates a 48-hour customer link with the app's service identity. The source is in `support_group.ts` (backend) and `web/src/support_group.ts` (page).
- `test/test_msg_center/group_ext_sample/`: one minimal file per kind of extension. `setup_group.ts` creates the group and saves the hook secrets, `hook_server.ts` does signature verification and the allow rules, `panel/index.html` is the panel page, and `app_backend.ts` demonstrates the login code flow of customer sign-in.

## Debugging

- To check that the configuration is written correctly: `group.get_config`, `group.list_sessions`. When a write fails, the error reason points to the item, for example `invalid-panel-decl:untrusted-origin:<id>`, `invalid-hook-binding`, `invalid-group-limits`, `unsupported-required-feature:<value>`, `guests-require-named-restricted-session`.
- To check whether someone can do something: `group.check_access { group_did, session_id, action }`, where `action` is `session.read`, `session.post` or a capability name; it returns `allowed` and `reason`.
- When a hook denies, look at the reason: `hook-denied` means the service answered deny; `hook-unavailable` means the service was unavailable (address unreachable, timeout, redirected, or the service returned non-2xx after failing to verify the signature). First confirm that the node running msg-center can reach the `service` address, then that the service uses the latest secret.
- A panel shows "This panel is unavailable.": confirm that the app is running and that `entry_url` opens directly in a browser; if the page needs login, open the app on its own and log in first.
- Delete the group after testing: `group.delete { group_did }`; only the group owner can delete it.
- The `buckyos` CLI has no group commands. For debugging, call msg-center directly with a kRPC client; see `test/test_msg_center/group_ext_sample/common.ts` for how.

## Implementation

- `src/frame/msg_center/src/group_types.rs`: group configuration, group session rules, limits, panel declarations, hook bindings and their validation, client restrictions
- `src/frame/msg_center/src/group_service.rs`: the `group.*` methods: creating groups, changing configuration, rotating hook secrets, calling hooks, access checks, the guest entry, determining the actor and the client
- `src/frame/msg_center/src/owner_session.rs`: extracting the caller and the app identifier from the session token
- `src/frame/msg_center/src/msg_center.rs`: how `msg.post_send` handles group messages (`to_session`)
- `src/frame/msg_center/src/group_http.rs`, `group_remote.rs`, `group_sync.rs`: cross-Zone access and synchronization
- `src/kernel/buckyos-api/src/group_hook.rs`: hook signing, verification and secret generation
- `src/kernel/buckyos-api/src/app_availability.rs`: the app identifier in the session token (`appid`)
- `src/kernel/buckyos-api/src/rbac_config.rs`: the permission to create groups (`obj://msg-center/group`)
- `src/rootfs/etc/boot_gateway.yaml`: the gateway's login check and redirect for app subdomains (affecting panel and hook addresses)
- `src/frame/control_panel/src/app_login.rs`: customer sign-in (`user.app_login.issue`, `auth.app_login.exchange`, `apps.app_login.*`)
- `src/frame/control_panel/src/exclusive_invite.rs`: customer links and `return_path` validation
- `src/kernel/buckyos-api/src/hybrid_sso.rs`: the validity periods and issue rates of login codes and customer links
- `src/frame/desktop/src/app/messagehub/extensions/`: MessageHub's panel host (iframe, query parameters, trusted origins, load timeout) and the display of extension information
- `src/frame/desktop/src/app/messagehub/guest/`: the guest page
- `src/frame/desktop/src/app/messagehub/datamodel/sessionApi.ts`: MessageHub's wrappers for the group interfaces
- `src/frame/desktop/src/app/app-service/pages/DetailPage.tsx`: the "Customer sign-in by this App" switch
- `../buckyos-websdk/src/app_login.ts`: the SDK's customer sign-in functions
- `src/apps/sys_test/support_group.ts`, `src/apps/sys_test/web/src/support_group.ts`: the support group example
- `test/test_msg_center/group_ext_sample/`: minimal samples

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [Self-Host Group v2](../design/message_hub/Self-Host-Groupv2.md)
- [App extension architecture for BuckyOS self-host groups](<../design/message_hub/BuckyOS Self-host Group的应用扩展架构设计.md>)
- [Extending the self-host group](../design/sdk/扩展self-host-group.md)
- [Session Only Member design](<../design/message_hub/Session Only Member 设计.md>)
