# 应用嵌入会话与发送回执

## 1. 范围与协议

msg-center 管理用户在应用里发给 Agent 的原生会话与消息。系统页从父窗口 origin 和应用列表确定 AppId，用根域用户身份调用以下方法。普通应用令牌不能直接使用这些方法。对外只返回会话标识、受理与执行状态，以及有限的错误码，见 [嵌入协议](../../sdk/zh_CN/app-conversation-embed.md)。

| 方法 | 语义 |
| --- | --- |
| `msg.open_app_session` | 给定 session_id 只恢复。给定 peer_did 和 conversation_key 打开或创建，只有 peer_did 时显式新建。初始标题只在创建时写入。 |
| `msg.send_app_request` | 在已验证 ui.source 的活动会话里提交一条文本或附件消息。相同请求号和内容复用首次受理结果，不同内容报 conflict。 |
| `msg.get_app_request` | 用 owner、app_id、session_id、request_id 查询受理与投递结果，不发送消息。 |
| `ui.message_status` | 系统页拿到已受理的消息 ID 后，以用户身份在目标 Agent 按会话和消息查找实际处理它的回合。合并输入共享同一个回合结果。 |

## 2. 数据分类

已注册的会话、来源和记忆模式、消息及投递、受理回执和 Agent 输入日志均沿用各服务的持久数据。iframe 的握手、排队消息、超时计时器、同进程并发锁和已读缓存均可丢弃。页面关闭前尚未投递的输入由应用自己保留。

## 3. 存储策略

复用 msg-center 的 RDB 与 [现有消息存储](Message%20Center%20Durable%20Data%20Schema.md)。消息正文、附件继续由 buckets.rs 在现有 messages、attachments 桶按消息和附件对象 ID 绑定，删除与原生消息一致。回执没有额外正文或副本。执行状态由 OpenDAN 从已有的会话状态与工作日志按需读取。

## 4. 键与值

| 已有表 | 键及值 |
| --- | --- |
| owner_sessions | 主键 (owner, session_id)。业务键会话的 ID 为 app- 加 SHA-256 的十六进制值，输入为 JSON 数组 [owner DID, AppId, Agent DID, trim 后的业务键]。显式新建用随机 UUID。origin 保留应用标记，用于删除后的归属判断。 |
| owner_ui_session_states | (owner, session_id, state_key) 下的 ui.source 和 memory_mode 与注册行在同一事务中创建。只对首次创建者生效。同一键不能通过改模式另建会话。 |
| msg_idempotency | (scope, owner_scope, idempotency_key) 分别为 app_send_v1、发送邮箱地址、[AppId, trim 后的请求号] 的 JSON 数组的 SHA-256 十六进制值。result_json 包含 digest 与 post，前者为最终文本及有序附件的内容摘要，后者沿用 PostSendResult。与 SENT 记录和投递记录同事务提交。 |
| delivery_records | 按回执中的 delivery_id 查终态。传输失败和 Agent 失败分开。 |

## 5. 版本

msg-center 数据库版本从 13 升到 14，表、约束和索引保持不变。业务键及回执的首版由 app- 和 app_send_v1 区分。未改变任何既有操作的结果编码。

## 6. 升级与清理

旧会话仍按 ui.source 校验，已有 post_send、dispatch 记录按原格式读取。Node Updater 在旧库的离线副本上校验版本与物理布局，保留数据并更新版本标记。布局异常或来源版本不受支持时停止，原库不变。幂等记录在受理 30 天后进入现有按容量清理的范围，实际删除前继续命中。清理后查无记录，重新提交可能产生新消息。应用不得把未命中当作从未执行的证明。

## 7. 扩展边界

冻结 ID 的推导、摘要算法和免重范围。新版本若更改含义须另立版本并保留旧键的读取路径。应用不能指定消息作者、路由或回执中关联的 Agent 消息。回执不能返回对话正文、工具输出或内部错误。

## 8. 查询与并发

会话、来源、受理和投递分别按主键查询。首次创建通过唯一约束选出创建者，后续打开只读。相同请求的并发重试优先在服务内串行，持久层以复合主键兜底。查询不等待首次请求提交，未命中时允许稍后再查。Agent 追溯使用当前回合与历史 TurnStarted、InputBatch 记录，不从最近一条状态推测。

不同进程可能在数据库提交前各自写入一个消息对象。事务确定复用已有回执后，当前进程只清理自己生成且与已受理消息 ID 不同的正文和附件绑定。清理失败记警告，不改变已受理结果。对象存储和数据库没有跨服务事务，写入后进程崩溃仍可能留下未关联的对象。
