<!-- source: doc/zh_CN/flow-kevent-kmsg.md blob: 0a67e030fe18b895c6dc8d469896701dd9b6ae7f -->
# Kernel flow: kevent and kmsg

Besides question-and-answer kRPC calls, services need two kinds of asynchronous communication: one is "something changed, whoever cares should take a look", the other is "this message must be delivered, and it only counts once the other side has processed it". BuckyOS has one kernel component for each: kevent is the kernel's event notification mechanism and delivers on a best-effort basis; kmsg is the kernel's reliable message queue, where messages are written to disk, consumed by cursor and acknowledged by the consumer. This article covers how the two divide the work, their data structures, the subscription and delivery flows, how the code actually uses them, and how events and messages travel between nodes. It is written for developers who want to use events or queues in a service. After reading it you should be able to decide which one fits a scenario and know how to combine the two.

## Why two mechanisms

| | kevent | kmsg |
| --- | --- | --- |
| Problem it solves | Tells subscribers "something changed" | Hands a message to a consumer reliably |
| Written to disk | No, memory only | Yes, stored in a sled database |
| Loss | Possible: transport disconnects, full reader queues, process restarts | None, unless past the retention limit or deleted on purpose |
| Acknowledgement | None | The consumer commits an acknowledgement (ack), advancing the cursor |
| Payload | JSON, at most 64 KiB | Arbitrary bytes, with metadata |
| Where it runs | Inside node-daemon on each node | A separate kernel service, `kmsg` |

In the code the two are combined in one fixed way: **kevent wakes things up; reliability comes from kmsg, a database, or the consumer's own periodic check.** If kevent loses an event, the worst outcome is that the consumer notices the change one polling period later, not that data is lost. So any data that "causes errors if lost" must not live only in a kevent event.

## kevent: best-effort event notification

### Events and names

An event (`Event`) contains:

- `eventid`: the event name;
- `data`: a JSON payload;
- `source_node`: the publisher;
- `source_pid`: the publishing process;
- `ingress_node`: the node that received it first;
- `timestamp`: a timestamp in milliseconds.

Event names come in two kinds:

- Global events start with `/` and are split into segments like a path, for example `/obj/taskmgr/<task_id>/changed`. Global events are dispatched by the local kevent service to every matching subscriber, across processes and containers.
- Local events do not start with `/`, for example `session_changed`. Local events are dispatched only inside the process that publishes them and never leave it.

A subscription gives a set of patterns. In a global pattern, `*` matches one segment and `**` matches zero or more segments; for example `/obj/taskmgr/**` subscribes to all task events. Local patterns can only match names exactly.

### How events travel within a node

The kevent service runs inside the node-daemon process and has three entry points:

- HTTP port `3181`, path `/kapi/kevent`: for browsers and stateless callers. NodeGateway forwards `/kapi/kevent/*` straight here.
- Native TCP port `3183`: for processes in containers. One connection can register several readers; when the connection drops, those readers are all removed.
- A shared-memory ring buffer: for processes that share the host's `/tmp` with node-daemon. The default file is `/tmp/buckyos_kevent_ringbuffer_v2.shm`.

```mermaid
flowchart LR
    subgraph host[Same node]
      K[Kernel services<br/>shared memory] -- write own ring --> R[(Ring buffer)]
      R -- import thread --> D[kevent service in node-daemon]
      A[App in a container] -- TCP 3183 --> D
      B[Browser WebUI] -- HTTP /kapi/kevent --> GW[NodeGateway] --> D
      D -- dispatch --> A
      D -- mirror --> R
    end
```

The buckyos-api runtime picks the transport by runtime type: processes of type `Kernel` and `KernelService` (system services started directly by node-daemon, including Control Panel, nfs-server and others) use shared memory; `AppService` (apps in containers) and `FrameService` use the TCP bridge, with the address taken from the environment variable `BUCKYOS_KEVENT_DAEMON_ADDR`, or, if it is not set, the local service address (inside a container, the host's gateway address) plus `3183`.

In the shared-memory area, each publishing process has one ring. The area holds at most 16 rings, each with 512 slots of 2 KiB; an event larger than 2 KiB after serialization cannot take this path, and publishing it fails with an error. Rings held by processes that have exited are reclaimed. When more than 16 processes on the same node use shared memory at the same time, later processes get no kevent client and can only rely on their own polling. node-daemon has an import thread that keeps reading all the rings and hands the events to the kevent service for dispatch; it also mirrors events that arrive over TCP and HTTP back into the ring buffer, so that processes reading shared memory directly can see them too.

### Subscribing and reading

In Rust, the subscriber calls `create_event_reader(patterns)` to get a reader, then calls `pull_event(timeout)` in a loop; the publisher calls `pub_event(eventid, data)`. Each reader has a queue of 1024 entries on the server; when it is full, the oldest events are dropped.

Browsers subscribe through buckyos-websdk: they send a POST to `/kapi/kevent/stream` with the patterns and a keepalive interval, and the server returns an `application/x-ndjson` stream with one JSON object per line. Actual output on a development Zone:

```text
{"type":"ack","connection_id":"http_stream_5","keepalive_ms":1000}
{"type":"keepalive","at_ms":1796378169166}
```

When there is an event, a line `{"type":"event","event":{...}}` appears. On the browser side, only global patterns can be subscribed. `/kapi/kevent/publish` is used to publish global events over HTTP.

### What is not guaranteed

- If the transport is disconnected when publishing (for example while node-daemon is restarting), the event is dropped; this is only counted and logged with rate limiting, and does not make the caller's business operation fail.
- When a reader is slow and its queue is full, the oldest events are pushed out.
- Nothing is written to disk; after a process or node-daemon restarts, earlier events are gone.
- There is no acknowledgement and no redelivery.

## kmsg: the reliable message queue

### Data structures

- Queue: identified by a URN (Uniform Resource Name) of the form `<appid>::<owner>::<name>`, created by `create_queue`.
- Message: a `Message` has four fields. `index` is a sequence number that increases monotonically within the queue, `created_at` is the time it was written, `payload` is the byte payload, and `headers` are string key-value pairs.
- Subscription: has a subscription ID and a cursor; the cursor points to the next message to read.

The queue configuration `QueueConfig` has these fields:

- `max_messages`: the maximum number of messages to keep;
- `retention_seconds`: how long messages are kept;
- `sync_write`: whether writes go to disk synchronously;
- `keep_acked`: whether acknowledged messages are kept;
- four `other_*_can_*` fields: whether other apps and other users can read and write.

kmsg is a kernel service, with the kRPC path `/kapi/kmsg` and port `4030`. The scheduler runs one instance of it, on the OOD (Owner Online Device, the node that hosts the core services) or on a Server-type node. The data is stored with sled in `$BUCKYOS_ROOT/local/kmsg/` on that node, split into several trees: queues, queue metadata, messages, subscriptions and so on. Subscription cursors are stored there too and survive a service restart.

### Post, subscribe, fetch, acknowledge

```mermaid
sequenceDiagram
    participant P as Producer
    participant Q as kmsg
    participant C as Consumer
    P->>Q: post_message(queue, msg)
    Q-->>P: index
    C->>Q: subscribe(queue, position)
    Q-->>C: sub_id
    C->>Q: fetch_messages(sub_id, n, auto_commit=false)
    Q-->>C: [Message...]
    C->>C: Process
    C->>Q: commit_ack(sub_id, index)
```

- `subscribe` has three starting points: `Earliest` starts from the earliest message, `Latest` reads only new messages from now on, and `At(index)` starts from a given sequence number.
- `fetch_messages` takes several messages at a time. When `auto_commit` is true, the cursor advances as soon as the messages are taken; when it is false, the consumer must call `commit_ack`.
- `commit_ack` is cumulative: acknowledging up to a sequence number means that message and all before it have been processed.
- `seek` moves the cursor to a given position, for reading again. `read_message` reads directly by sequence number, without a subscription.

Retention rules:

- By default `keep_acked` is false, which gives producer-consumer semantics: a message is deleted once all subscriptions have acknowledged it. When consumption is working normally, the queue is mostly empty. A queue without subscriptions is not trimmed by this rule.
- When `keep_acked` is true, it has log semantics: acknowledged messages are kept too and can be replayed.
- `max_messages`, `retention_seconds` and `delete_message_before` delete messages whether or not they have been consumed. Queues used for reliable delivery usually do not set these limits.

## Using them together: kevent wakes up, kmsg or polling is the safety net

### Example 1: delivering input to an Agent session

OpenDAN (the Agent runtime of BuckyOS) creates one kmsg queue for each Agent Session, named like `opendan.session.<hash>`. When there is new input:

1. The sender first writes the input into the queue with `post_message` and gets a sequence number.
2. It then publishes the global event `/opendan/<agent_id>/session/<sid>/input`.
3. The session's consumer loop subscribes to this event and waits with a timeout: when the event arrives it fetches from kmsg right away; if the event is lost, it still fetches after the timeout.
4. Processed input is acknowledged only up to the point where processing is contiguous.

When no kevent client is available (for example the bridge address cannot be reached), OpenDAN falls back to pure polling. It still works, only more slowly.

### Example 2: waiting for a task to finish

`wait_for_task_end_kevent` in buckyos-api waits for a task in task-manager to finish:

1. It subscribes to `/obj/taskmgr/<task_id>/changed`.
2. Every time it is woken up, or every time a polling interval passes, it reads the task status again over kRPC and goes by the status it reads.
3. If the subscription fails, it relies on polling alone.

Here the reliable party is task-manager's database; the event only lets the waiting side read a little earlier.

### Other users in the code

| Component | Events published |
| --- | --- |
| task-manager | Task changes `/obj/taskmgr/<task_id>/changed`; task tree `/obj/taskmgr/<root_id>/tree` |
| msg-center | Mailbox changes, of the form `/obj/msg-center/owners/<owner>/sessions/<sid>/<event>` |
| nfs-server | Bucket changes `/bucket/<bucket_id>`; quota alerts `/bucket-quota/<kind>/<pool>` |
| aiworkspace, OpenDAN's object providers | Changes to their own objects, all in the form `/obj/<host>/...` |

Subscribers include HomeStation, OpenDAN, the Desktop and others. Object event names are built in one place by `obj_event_key`; to subscribe to an object and its child objects, use the `.../**` pattern returned by `obj_event_pattern`.

The main user of kmsg in the system is OpenDAN's session input.

## Access control

Unlike other system services, neither of them currently authenticates callers:

- kevent: the HTTP entry point `/kapi/kevent/*` does not require a session token, and the gateway forwards it to kevent before any check; ports `3181` and `3183` listen on all addresses.
- kmsg: it does not verify tokens and does not check caller permissions; the four `other_*_can_*` fields in `QueueConfig` are currently not enforced. Any caller that knows a queue's URN can read and write that queue.

The gateway forwards `/kapi/kevent/*` and `/kapi/kmsg` without regard to where the request comes from, so they can also be reached through the Zone's external entry point (`https://<zone>/kapi/...`). Design for this as it stands: do not put sensitive data in events or queue messages, and do not treat a received event or message as proof that "some service really did something"; when you need something you can trust, go back to an authenticated service interface and read it there. For host firewall recommendations see [Paths and ports](../sdk/enterprise/paths-and-ports.md); for the permission boundaries of each service see [Permissions and privacy](permission-and-privacy.md).

## Across nodes

kevent currently only travels within the local node: a global event published on a node is received only by subscribers on that same node. A browser's subscription lands on whichever node the gateway forwards it to.

> **Planned (partly implemented):** the kevent service already has an interface for forwarding to other nodes. The `ingress_node` in `Event` records the node that first received the event, and only events received on the local node are forwarded again, to avoid loops between nodes. This forwarding is currently wired up only in tests; production code registers no peers, so in a multi-node Zone changes on other nodes have to be found by polling.

kmsg does not have this problem: it has only one instance, and processes on other nodes reach it over kRPC through NodeGateway; for the flow see [Kernel flow: kRPC end to end](flow-krpc.md). The cost is that the queue data lives only in `local/` on that one node; when the instance moves to another node, the existing queues do not follow it. OpenDAN therefore treats "queue does not exist" as a recoverable case: it first resets the consumption progress, then recreates the queue under its fixed name; producers that deliver in the meantime get a `queue_missing` error.

## Implementation

- `src/kernel/buckyos-api/src/kevent_client.rs`: `KEventClient`, the event structure, name and pattern rules, transport selection, best-effort publishing
- `src/kernel/buckyos-api/src/kevent_ringbuffer.rs`: the shared-memory ring buffer
- `src/kernel/buckyos-api/src/kevent_bridge.rs`: the TCP bridge transport
- `src/kernel/buckyos-api/src/runtime.rs`: building the kevent client by runtime type, `wait_for_task_end_kevent`
- `src/kernel/buckyos-api/src/object_url.rs`: `obj_event_key`, `obj_event_pattern`
- `src/kernel/buckyos-api/src/task_mgr.rs`: task event names
- `src/kernel/buckyos-api/src/msg_center_client.rs`: mailbox event names
- `src/kernel/buckyos-api/src/bucket_client.rs`: `bucket_event_id`
- `src/kernel/kevent/src/service.rs`: readers, dispatch, the peer forwarding interface and the loop-prevention rule
- `src/kernel/kevent/src/http.rs`: `/kapi/kevent`, `/stream`, `/publish`
- `src/kernel/kevent/src/native.rs`, `native_server.rs`: the native protocol and the TCP server
- `src/kernel/node_daemon/src/kevent_server.rs`: starting kevent inside node-daemon, the ring buffer import thread
- `src/rootfs/etc/boot_gateway.yaml`: the forwarding rule for `/kapi/kevent/*`
- `src/kernel/buckyos-api/src/msg_queue.rs`: kmsg data structures, client and RPC dispatch
- `src/kernel/kmsg/src/main.rs`, `sled_msg_queue.rs`: the kmsg service and sled storage
- `src/kernel/scheduler/src/system_config_builder.rs`: `add_kmsg`, the kmsg service spec
- `src/frame/lib_opendan/src/channel/mod.rs`, `channel/kmsg.rs`: OpenDAN's waker and kmsg input channel
- `src/frame/lib_opendan/src/ids.rs`: session queue names and wake-up event names
- `src/frame/lib_opendan/src/state/registry.rs`: delivering input and publishing the wake-up event
- `src/frame/opendan/src/main.rs`: wiring up the kmsg channel and the kevent waker
- `src/kernel/task_manager/src/server.rs`, `src/frame/msg_center/src/msg_center.rs`, `src/frame/aiworkspace/server/src/main.rs`, `src/frame/nfs_server/src/bucket/mod.rs`: event publishers
- buckyos-websdk `src/kevent_client.ts`: browser-side stream subscription

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [BuckyOS EventBus technical requirements](../design/arch/kevent/kevent.md)
- [kevent ring buffer design](../design/arch/kevent/kevent_ringbuffer.md)
- [kmsg interface definition](../design/arch/kmsg.md)
