# klog CAS、幂等与分页契约

## Meta CAS

meta 使用持久的集群级 `meta_revision`，初值 0。每次成功 put、每次实际删除已有 key 都在应用事务中将其加 1；put 返回该值作为记录 revision。删除后保留全局计数，重建不能复用旧版本。数字只用于相等比较，不表示某个 key 的修改次数；达到 u64 上限时拒绝继续提交，不能饱和后复用。

put/delete 的 `expected_revision`：缺省为无条件操作；0 表示仅在 key 不存在时成功；正数表示当前 key 必须存在且 revision 相等。冲突返回 HTTP 412、`VERSION_CONFLICT`、`retryable=false`，不修改业务状态或 meta_revision，但提交 Raft 应用位置。删除不存在的 key 是成功的空操作，不推进 meta_revision。失败后重新读取并由业务决定是否重试，不自动覆盖。

## Append 幂等

幂等键是 `(认证主体 DID, request_id)`，作用域是一个逻辑 klog 集群。主体来自认证中间件，客户端不能选择其他主体。可信 node 转发时将原始主体写入已签名的请求体，Leader 验证其仍具有 write 或 node 资格。节点能代表业务主体转发，这是现有受信任节点模型，不是业务端自行委托。

同一作用域、同一 request_id、相同规范化请求在五分钟窗口内返回首次日志 ID；不重写日志、不刷新去重时间。相同键而内容不同返回 HTTP 409、`IDEMPOTENCY_CONFLICT`、`retryable=false`，同样确定性提交应用位置。不同主体可使用相同 request_id。缺省 request_id 的原始 HTTP 请求不去重；显式空白 request_id 非法，非空值去除首尾空白后上限 128 字节。

规范化内容包括 message、客户端显式提供的 timestamp/node_id、level（缺省 Info）、source（去除首尾空白，空值等于未提供）、attrs（空值等于空 map，按键排序）。显式时间/节点字段与未提供不同；服务端补的日志 ID、时间和节点值不进入内容摘要。转发保留这些原始可选字段，因此缺省参数的重试不会因切换接入节点而冲突。使用已有 sha2 计算固定序列化内容的 SHA-256；该摘要只用于内容一致性判断，不替代认证。

去重窗口继续以已复制 `accepted_at_ms` 的单调逻辑时钟为准，边界为首次接受时间后 300000 ms（包含端点）。窗口内命中/冲突均不续期；超过窗口允许产生新日志。窗口不是永久 exactly-once 承诺，也不以用户 timestamp 推进。记录会进入快照，重启、切主和快照安装不能改变判定；确定性 GC 已通过复制的 Maintain 命令分批执行，见 [容量治理](capacity.md)。

Rust 客户端提供 `prepare_append`：在第一次发送前生成并保留 request_id；调用方保存返回的请求，每次重试 clone 同一请求。每次 HTTP 请求重新签名。`append_log` 缺 ID 时仍可生成，但重新调用缺 ID 的请求是新操作。超时、断连、5xx 表示结果可能未知；同键同内容可在窗口内重试。409 幂等冲突和 412 CAS 冲突不自动重试；429 按退避提示重试。没有通用无限自动重试循环。

## Meta 分页

`KLogMetaQueryRequest` 新增 `cursor`，响应包含 `items`、`next_cursor`、`revision`。key 精确查询不能与 prefix/cursor 同时使用。列表按 key 的 UTF-8 字节字典序升序，每页默认 200、最大 2000 项；limit 可以在续页时改变。

首请求使用 prefix（省略为全部），返回本页和后续游标；`next_cursor=null` 表示完成。游标是调用者必须原样传回的不透明十六进制字符串（有界 bincode 编码），版本 1，绑定规范化 prefix、strong_read、最后 key 和 meta_revision。续页是严格大于最后 key 的排他范围，不依赖最后 key 仍存在。请求参数与游标不符、格式未知或超过大小限制返回 400。

每页在状态机 mutation 锁内同时读取版本和数据。续页要求 meta_revision 完全相同；期间任意 meta put/实际 delete 都返回 HTTP 409、`CURSOR_STALE`、`retryable=false`，调用者须丢弃已收集页面并从头查询。日志 append 不改变 meta_revision，不使游标过期。该协议没有跨请求 MVCC，写入频繁时可能需要多次重新遍历。strong_read 继续逐页使用 Leader 屏障；普通查询可读到落后副本，但完整成功的分页保持同一 meta 版本。游标不承担权限认证，不得跨逻辑集群使用。

## 持久格式与接入

本批契约最初使用格式 3；后续容量治理已将未发布的内部网络、持久 envelope、state store 升为 4；后续流式快照采用独立版本 5、状态根目录布局 1，见 [流式快照设计](snapshot-streaming.md)。状态元信息增加 meta_revision；去重记录增加内容摘要，索引键是无歧义序列化的 `(DID, request_id)`。业务 apply 原子性仍由 WriteBatch 和 mutation 锁提供；快照恢复使用完整 generation 原子切换。旧实验格式拒绝读取，不自动清库或迁移；正式启用前仍须提供 Node Updater reader。

本批只修改 klog 的既有 HTTP/JSON-RPC 接口与内部转发协议，不把服务切换到另一个 RPC 框架，本批 API 契约不新增依赖，不接入 system-config 冷启动。后续容量治理已获批准复用 fs2。

上述 HTTP 错误状态用于 REST 及节点转发。JSON-RPC 沿用 HTTP 200 的协议错误响应，`error.data` 中保留相同 error_code、retryable 和 trace_id；调用方不能只按 HTTP 状态判断成功。

## 对应实现与验收

- `src/kernel/klog/src/state_store/`：全局版本、原子 CAS、去重摘要与带版本页面。
- `src/kernel/klog/src/network/`、`src/kernel/klog/src/rpc/`、`src/kernel/klog/src/service/mod.rs`：可信转发主体、错误契约、游标与客户端 prepare。
- `src/kernel/klog/src/test/`、`src/kernel/klog_daemon/tests/`：删除重建 ABA、CAS 删除、并发重复/冲突、跨主体隔离、重启/快照/切主、分页边界与游标失效。

正式文档中 klog 仍是未随系统安装的模块；未新增系统 SDK、前端或管理手册入口。

## 容量诊断

admin 签名的 GET /klog/admin/capacity 返回本节点已应用的水位、累计删除计数和有界过期采样，以及本地磁盘、维护任务和 snapshots 空间预留统计。沿用 admin 的 loopback 限制，不经过 Leader 屏障，不转发；不是集群一致性或读取就绪证明。过期采样最多 128 项，has_more 指示是否截断，不能解释为全量条数。字段与统计生命周期见 [容量治理](capacity.md)。state.status 为 ready 时才有水位与过期采样字段；锁被占用返回 busy，采样等待超过 250 ms 返回 timed_out，读取失败返回 error/message。这些诊断均返回 HTTP 200，snapshots/disk/maintenance 仍可读取，不以零值或缓存代替不可用状态。调用方必须先检查 status。此未发布管理接口的调整不改变格式 4 的持久结构或 Raft 命令。

## 日志保留范围

日志查询响应增加 retained_through，表示实际已经清除的 ID 前缀。显式 start_id/end_id 落入该范围时返回 410 LOG_TRIMMED、retryable=false；客户端需从消费者的恢复点或保留范围之外重新查询，不能把它当成空页。无显式下界的查询返回现存日志与水位。数据与水位在同一 mutation 锁下读取。

业务日志删除与幂等结果保留相互独立：窗口内重试仍返回首次 ID，该日志可能已经被管理员确认的安全水位清除。未过期幂等结果不能为了腾空间提前删除。

## 查询资源预算

日志与 meta 查询增加本地扫描/响应字节和时间预算。超限返回 HTTP 422、`QUERY_BUDGET_EXCEEDED`、`retryable=false`；JSON-RPC 仍以 error.data 表达。不会返回部分成功页面或伪造结束游标。meta 的下一项预读只计扫描，不计本页响应；游标版本与 CAS 规则不变。默认值、取消边界与调用方处理见 [查询资源设计](query-resources.md)。
