# 内核流程：kevent 与 kmsg

服务之间除了一问一答的 kRPC 调用，还需要两种异步通信：一种是“某个东西变了，关心的人来看一眼”，另一种是“这条消息必须送到，对方处理完才算数”。BuckyOS 用两个内核组件分别承担：kevent 是内核的事件通知机制，只尽力投递；kmsg 是内核的可靠消息队列，消息落盘、按游标消费、由消费者确认。本文讲两者的分工、数据结构、订阅与投递流程，代码里真实的使用方式，以及事件和消息在节点之间怎样传播。读者是要在服务里用事件或队列的开发者；读完应能判断一个场景该用哪一个，并知道怎样把两者配合起来用。

## 为什么要两套机制

| | kevent | kmsg |
| --- | --- | --- |
| 解决的问题 | 告诉订阅者“有变化” | 把一条消息可靠地交给消费者 |
| 是否落盘 | 否，只在内存里 | 是，存在 sled 数据库里 |
| 丢失 | 可能丢：传输断开、读者队列满、进程重启 | 不丢，除非超过保留期限或主动删除 |
| 确认 | 没有 | 消费者提交确认（ack），按游标推进 |
| 载荷 | JSON，最大 64 KiB | 任意字节，带元数据 |
| 运行位置 | 每个节点的 node-daemon 里 | 一个独立的内核服务 `kmsg` |

两者在代码里有一个固定的配合方式：**kevent 负责唤醒，可靠性由 kmsg、数据库或消费者自己的定期检查来保证。** kevent 丢了一个事件，最坏的结果是消费者晚一个轮询周期才发现变化，而不是丢数据。所以，凡是“丢了会出错”的数据，不要只放在 kevent 事件里。

## kevent：尽力投递的事件通知

### 事件和名字

一个事件（`Event`）包含：

- `eventid`：事件名；
- `data`：JSON 载荷；
- `source_node`：发布者；
- `source_pid`：发布进程；
- `ingress_node`：最先接收它的节点；
- `timestamp`：毫秒时间戳。

事件名分两类：

- 全局事件以 `/` 开头，像路径一样分段，例如 `/obj/taskmgr/<task_id>/changed`。全局事件经本节点的 kevent 服务分发给所有匹配的订阅者，可以跨进程、跨容器。
- 本地事件不以 `/` 开头，例如 `session_changed`。本地事件只在发布它的进程内部分发，不出进程。

订阅时给出一组模式（pattern）。全局模式里 `*` 匹配一段，`**` 匹配零段或多段，例如 `/obj/taskmgr/**` 订阅所有任务事件。本地模式只能按名字精确匹配。

### 本机内怎样传递

kevent 服务运行在 node-daemon 进程里，对外有三个入口：

- HTTP 端口 `3181`，路径 `/kapi/kevent`：给浏览器和无状态调用方用。NodeGateway 把 `/kapi/kevent/*` 直接转到这里。
- 原生 TCP 端口 `3183`：给容器里的进程用，一个连接上可以注册多个读者，连接断开时这些读者一起被清除。
- 共享内存环形缓冲区：给和 node-daemon 共用宿主机 `/tmp` 的进程用，默认文件是 `/tmp/buckyos_kevent_ringbuffer_v2.shm`。

```mermaid
flowchart LR
    subgraph host[同一节点]
      K[内核服务<br/>共享内存] -- 写自己的环 --> R[(环形缓冲区)]
      R -- 导入线程 --> D[node-daemon 里的 kevent 服务]
      A[容器里的应用] -- TCP 3183 --> D
      B[浏览器 WebUI] -- HTTP /kapi/kevent --> GW[NodeGateway] --> D
      D -- 分发 --> A
      D -- 镜像 --> R
    end
```

buckyos-api 运行时按运行时类型选择传输方式：`Kernel`、`KernelService` 类型的进程（node-daemon 直接拉起的系统服务，包括控制面板、nfs-server 等）用共享内存；`AppService`（容器里的应用）和 `FrameService` 类型用 TCP 桥接，地址取环境变量 `BUCKYOS_KEVENT_DAEMON_ADDR`，没有时用本机服务地址（容器里是宿主机的网关地址）加 `3183`。

共享内存区里，每个发布进程占一个环。区内最多 16 个环，每环 512 个槽，每槽 2 KiB；序列化后超过 2 KiB 的事件走不了这条路，发布时直接报错。已经退出的进程占的环会被回收；同一节点上同时使用共享内存的进程超过 16 个时，后来的进程拿不到 kevent 客户端，只能靠各自的轮询。node-daemon 有一个导入线程不断读取各个环，把事件交给 kevent 服务分发，同时把来自 TCP 和 HTTP 的事件镜像回环形缓冲区，让直接读共享内存的进程也能看到。

### 订阅与读取

在 Rust 里，订阅方调用 `create_event_reader(patterns)` 得到一个读者，再循环调用 `pull_event(timeout)`；发布方调用 `pub_event(eventid, data)`。每个读者在服务端有一个容量 1024 的队列，满了就丢掉最旧的事件。

浏览器通过 buckyos-websdk 订阅：向 `/kapi/kevent/stream` 发 POST，带上模式和心跳间隔，服务端返回 `application/x-ndjson` 流，一行一个 JSON。开发 Zone 上的实际输出：

```text
{"type":"ack","connection_id":"http_stream_5","keepalive_ms":1000}
{"type":"keepalive","at_ms":1796378169166}
```

有事件时会出现 `{"type":"event","event":{...}}` 一行。浏览器侧只能订阅全局模式。`/kapi/kevent/publish` 用来经 HTTP 发布全局事件。

### 不保证什么

- 发布时传输断开（例如 node-daemon 正在重启），事件被丢弃，只计数并限速打日志，不会让调用方的业务操作失败。
- 读者处理慢、队列满时，最旧的事件被挤掉。
- 不落盘，进程或 node-daemon 重启后，之前的事件都没有了。
- 没有确认，也没有重发。

## kmsg：可靠消息队列

### 数据结构

- 队列：用 URN（Uniform Resource Name）标识，格式是 `<appid>::<owner>::<name>`，由 `create_queue` 创建。
- 消息：`Message` 有四个字段。`index` 是队列内单调递增的序号，`created_at` 是写入时间，`payload` 是字节载荷，`headers` 是字符串键值对。
- 订阅：有一个订阅 ID 和一个游标，游标指向下一条要读的消息。

队列配置 `QueueConfig` 有这些字段：

- `max_messages`：最多保留多少条；
- `retention_seconds`：消息保留多久；
- `sync_write`：是否同步落盘；
- `keep_acked`：已确认的消息是否保留；
- 四个 `other_*_can_*`：别的应用、别的用户能否读写。

kmsg 是一个内核服务，kRPC 路径 `/kapi/kmsg`，端口 `4030`。调度器为它安排一个实例，放在 OOD（Owner Online Device，承载核心服务的节点）或 Server 类节点上。数据用 sled 存在该节点的 `$BUCKYOS_ROOT/local/kmsg/`，分成队列、队列元数据、消息、订阅等几棵树。订阅的游标也存在里面，服务重启后还在。

### 发送、订阅、拉取、确认

```mermaid
sequenceDiagram
    participant P as 生产者
    participant Q as kmsg
    participant C as 消费者
    P->>Q: post_message(queue, msg)
    Q-->>P: index
    C->>Q: subscribe(queue, position)
    Q-->>C: sub_id
    C->>Q: fetch_messages(sub_id, n, auto_commit=false)
    Q-->>C: [Message...]
    C->>C: 处理
    C->>Q: commit_ack(sub_id, index)
```

- `subscribe` 的起点有三种：`Earliest` 从最早的消息开始，`Latest` 只读之后的新消息，`At(index)` 从指定序号开始。
- `fetch_messages` 一次取若干条。`auto_commit` 为真时取出即推进游标，为假时要由消费者调用 `commit_ack`。
- `commit_ack` 是累积确认：确认到某个序号，意味着它和它之前的消息都处理完了。
- `seek` 把游标移到指定位置，用来重读。`read_message` 按序号直接读，不需要订阅。

保留规则：

- 默认 `keep_acked` 为假，是生产者-消费者语义：一条消息被所有订阅都确认之后就删除。消费正常时，队列基本是空的。没有订阅的队列不会因此被裁剪。
- `keep_acked` 为真时是日志语义，确认过的消息也保留，可以回溯。
- `max_messages`、`retention_seconds` 和 `delete_message_before` 会不管有没有被消费就删除消息。用作可靠投递的队列一般不设这些上限。

## 一起用：kevent 唤醒，kmsg 或轮询兜底

### 例子一：给 Agent 会话送输入

OpenDAN（BuckyOS 的 Agent 运行时）给每个 Agent Session 建一个 kmsg 队列，名字形如 `opendan.session.<hash>`。有新输入时：

1. 投递方先 `post_message` 把输入写进队列，拿到序号。
2. 再发布全局事件 `/opendan/<agent_id>/session/<sid>/input`。
3. 会话的消费循环订阅这个事件，带超时等待：事件到了就立刻去 kmsg 拉取；事件丢了，超时之后也会去拉。
4. 处理完的输入，只确认到连续处理完的位置。

kevent 客户端拿不到时（比如桥接地址不可用），OpenDAN 退回纯轮询，功能不受影响，只是慢一些。

### 例子二：等待任务结束

buckyos-api 的 `wait_for_task_end_kevent` 等待 task-manager 里的一个任务结束：

1. 订阅 `/obj/taskmgr/<task_id>/changed`。
2. 每次被唤醒，或者每个轮询间隔到了，都通过 kRPC 重新读一次任务状态，以读到的状态为准。
3. 订阅失败时只靠轮询。

这里可靠的那一方是 task-manager 的数据库，事件只是让等待方早一点去读。

### 代码里的其它使用者

| 组件 | 发布的事件 |
| --- | --- |
| task-manager | 任务变化 `/obj/taskmgr/<task_id>/changed`；任务树 `/obj/taskmgr/<root_id>/tree` |
| msg-center | 邮箱变化，形如 `/obj/msg-center/owners/<owner>/sessions/<sid>/<event>` |
| nfs-server | 单桶和资源池的配额告警 `/bucket-quota/...`。桶里的键变化不走这些公开主题，见下一节 |
| aiworkspace、OpenDAN 的对象提供者 | 各自对象的变化，统一用 `/obj/<host>/...` 的形式 |

订阅方有 HomeStation、OpenDAN、Desktop 等。`/obj/…` 形式的对象事件名由 `obj_event_key` 统一构造，订阅一个对象及其子对象用 `obj_event_pattern` 得到的 `.../**` 模式。

### 桶键提醒：单独的、要登录的通道

键名可能透露用户在做什么，所以桶键的变化不进入上面的公开主题，走 kevent 里单独的一条通道 `/kapi/kevent/bucket_keys`：

- **订阅。** 应用带会话令牌 POST 一组完整的键名（最多 100 个），得到 NDJSON 流。只能订阅当前用户在本应用 `user` 桶里的键，不支持整桶、前缀、通配和跨应用。
- **鉴权。** kevent 先核对会话仍有效，再问 nfs-server 这个会话对每个键是否同时有 `subscribe` 和 `read`。开始前、投递前和空闲时都会核对，登出或失去权限后最迟 60 秒停止，并丢弃还没投递的提醒。查不到结果时先不投递。
- **内容。** 提醒只有桶、键和 `written` 或 `removed`，不含内容、对象 ID 和版本。只有 nfs-server 能发布，应用不能代发。
- **不保证送达。** 与 kevent 其它事件一样会丢，也不补发。

例如笔记应用跟踪 `heads/library`，收到提醒后用 `bucket.head` 核对入口版本。浏览器应用用 WebSDK 的 `BucketClient.watchKeys()`，它在连接、重连时和每 60 秒各核对一次，订阅不了时也能靠定期核对同步。

kmsg 在系统里的主要使用者是 OpenDAN 的会话输入。

## 访问控制

除桶键提醒以外，两者目前都不做调用方鉴权，和其它系统服务不同：

- kevent：除 `/kapi/kevent/bucket_keys*` 外，HTTP 入口 `/kapi/kevent/*` 不要求会话令牌，网关在任何检查之前就把它转给 kevent；`3181`、`3183` 两个端口监听在所有地址上。
- kmsg：不验证令牌，也不检查调用方权限；`QueueConfig` 里的四个 `other_*_can_*` 字段目前没有被执行。知道队列 URN 的调用方都能读写这个队列。

网关对 `/kapi/kevent/*` 和 `/kapi/kmsg` 的转发不区分请求从哪里来，所以经 Zone 的对外入口（`https://<zone>/kapi/...`）也能访问它们。使用时要按这个现状设计：事件和队列消息里不放敏感数据，不把收到的事件或消息当作“某个服务确实做了某件事”的证明，需要可信时回到有鉴权的服务接口去读。主机防火墙的建议见[路径与端口](../../sdk/zh_CN/enterprise/paths-and-ports.md)，各服务的权限边界见[权限与隐私](permission-and-privacy.md)。

## 跨节点

kevent 目前只在本节点内传播：一个节点上发布的全局事件，只有同一节点上的订阅者收得到。浏览器的订阅落在网关把它转到的那个节点上。

> **规划（部分实现）：** kevent 服务已经有向其它节点转发的接口。`Event` 里的 `ingress_node` 记录最先接收事件的节点，只有在本节点接收的事件才会再转发出去，避免在节点之间来回循环。这套转发目前只在测试里接通，生产代码里没有注册任何对端，所以多节点 Zone 里跨节点的变化要靠轮询发现。

kmsg 不存在这个问题：它只有一个实例，其它节点上的进程经 NodeGateway 用 kRPC 访问它，流程见[内核流程：kRPC 端到端](flow-krpc.md)。代价是队列数据只在那一个节点的 `local/` 里，实例换到别的节点时，原来的队列不会跟过去。OpenDAN 因此把“队列不存在”当作可恢复的情况：先重置消费进度，再按固定名字重建队列；这期间投递的生产者收到 `queue_missing` 错误。

## 对应实现

- `src/kernel/buckyos-api/src/kevent_client.rs`：`KEventClient`、事件结构、名字与模式规则、传输选择、尽力发布
- `src/kernel/buckyos-api/src/kevent_ringbuffer.rs`：共享内存环形缓冲区
- `src/kernel/buckyos-api/src/kevent_bridge.rs`：TCP 桥接传输
- `src/kernel/buckyos-api/src/runtime.rs`：按运行时类型构造 kevent 客户端，`wait_for_task_end_kevent`
- `src/kernel/buckyos-api/src/object_url.rs`：`obj_event_key`、`obj_event_pattern`
- `src/kernel/buckyos-api/src/task_mgr.rs`：任务事件名
- `src/kernel/buckyos-api/src/msg_center_client.rs`：邮箱事件名
- `src/kernel/buckyos-api/src/bucket_client.rs`：桶键提醒的路径和报文、`bucket_quota_event_id`
- `src/kernel/kevent/src/service.rs`：读者、分发、对端转发接口与防环规则
- `src/kernel/kevent/src/http.rs`：`/kapi/kevent`、`/stream`、`/publish`
- `src/kernel/kevent/src/bucket_keys.rs`：桶键提醒的订阅、鉴权时机与投递
- `src/kernel/kevent/src/native.rs`、`native_server.rs`：原生协议与 TCP 服务端
- `src/kernel/node_daemon/src/kevent_server.rs`：在 node-daemon 里启动 kevent，环形缓冲区导入线程，桶键提醒的会话和权限核对
- `src/rootfs/etc/boot_gateway.yaml`：`/kapi/kevent/*` 的转发规则
- `src/kernel/buckyos-api/src/msg_queue.rs`：kmsg 的数据结构、客户端与 RPC 分发
- `src/kernel/kmsg/src/main.rs`、`sled_msg_queue.rs`：kmsg 服务与 sled 存储
- `src/kernel/scheduler/src/system_config_builder.rs`：`add_kmsg`，kmsg 的服务规格
- `src/frame/lib_opendan/src/channel/mod.rs`、`channel/kmsg.rs`：OpenDAN 的唤醒器与 kmsg 输入通道
- `src/frame/lib_opendan/src/ids.rs`：会话队列名与唤醒事件名
- `src/frame/lib_opendan/src/state/registry.rs`：投递输入并发布唤醒事件
- `src/frame/opendan/src/main.rs`：组装 kmsg 通道与 kevent 唤醒器
- `src/kernel/task_manager/src/server.rs`、`src/frame/msg_center/src/msg_center.rs`、`src/frame/aiworkspace/server/src/main.rs`、`src/frame/nfs_server/src/bucket/key_events.rs`：事件发布方
- buckyos-websdk `src/kevent_client.ts`、`src/bucket_key_watch.ts`：浏览器侧的流式订阅与桶键提醒

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [BuckyOS EventBus 技术需求](../../design/arch/kevent/kevent.md)
- [kevent ringbuffer 设计](../../design/arch/kevent/kevent_ringbuffer.md)
- [kmsg 接口定义](../../design/arch/kmsg.md)
