# klog P2：CAS、幂等与分页实施记录

## 范围与提交状态

工作目录 `/home/bucky/work/buckyos-klog`，分支 `feature/klog`。上一批运行健康和认证缓存隔离已按用户要求提交为 `72b1b675f`（`Add klog health supervision and isolate authentication budgets`）。本批改动保留在工作区，尚未提交；没有推送、PR 或部署。

本批契约见 [API 契约](../design/klog/api-contracts.md)，持久原子性见 [持久状态设计](../design/klog/durable-state.md)。

## 实现

- meta 使用持久全局 `meta_revision`，成功 put 和实际 delete 原子推进，删除最后一个 key 后仍保留；put/delete 都支持 expected_revision。旧版本跨删除重建不能误通过 CAS，耗尽计数时停止应用。
- append 的幂等键由认证 DID 和规范化 request_id 构成，记录原始可选参数的规范化内容摘要。窗口内同键同内容返回原 ID，同键不同内容明确冲突。窗口沿用五分钟复制逻辑时钟，命中与冲突均不续期。
- 节点转发在签名 body 中携带原始主体，并检查其 write/node 资格；公开业务接口从认证主体取作用域。转发保留 timestamp/node_id 的原始可选值，因此缺省字段重试不会因接入节点或 Leader 改变而冲突。
- Rust 客户端公开 prepare_append，让调用方在首次发送前生成并保存请求 ID。空白 ID 交给服务端报参数错误，不悄悄替换成新的业务操作。
- meta 分页按 key 排他续查，返回集合版本和 next_cursor，游标绑定 prefix、strong_read、最后 key 与版本。每页在 mutation 锁内读取版本和数据；任意 meta 修改使续页报 CURSOR_STALE，日志 append 不影响游标。
- 转发保留业务错误码和 REST 状态：CAS 为 412、幂等/游标冲突为 409，均不可直接重试。JSON-RPC 继续以 HTTP 200 携带 error.data，客户端按错误信封判断。
- 移除生产代码中绕过 Raft 的旧 meta 修改和预先去重辅助方法；测试 fixture 的写入改为通过 apply_entry。原始日志存储接口不再自行用本地时间写去重索引。

## 验证

在 `src/` 下，以 `CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6` 运行：

- `cargo test -p klog -p klog_daemon --offline -- --test-threads=1`：143 passed，0 failed，包括库 84、daemon 单测 25、集成 34。
- 最终游标切片写法调整后，额外运行 `cargo test -p klog --offline --lib service::cursor -- --test-threads=1`。
- `cargo clippy -p klog -p klog_daemon --all-targets --offline` 与 `cargo fmt -p klog -p klog_daemon -- --check`；保留既有 Clippy/manifest 警告，本批未新增警告。

新增 7 项测试，既有用例同步契约。覆盖内存/RocksDB、三种磁盘快照、重启、删除重建 ABA、CAS 删除、失败批次与版本计数、版本耗尽、幂等窗口端点/不续期/时钟回拨、同键不同内容、不同 DID、并发重试、节点转发和切主、游标非法输入/绑定/Unicode 排序/空页/末页/版本失效。三节点测试均为本机隔离端口和临时目录。

首次全量运行发现两项旧 failover 测试以不同 payload 重试却期望成功，按新契约返回了 IDEMPOTENCY_CONFLICT；已改为相同请求的成功重试，并增加重启后内容冲突断言，再次全量通过。

## 格式、文档和接入

内部网络、持久 envelope、state store 与各类快照升为未发布格式 3，identity.json 仍为版本 1；同步更新 `src/kernel/node_updater/readers.toml` 的未发布边界。不转换或清除旧实验数据，正式接入前仍需可执行 reader 与升级测试。没有新增依赖。

已检索 `doc/zh_CN/`、`sdk/zh_CN/`、`buckyos-api`、分发的 cmd_skills、Cargo workspace、构建清单、rootfs 和 scheduler：正式文档仅说明 klog 未接入/不随系统安装，仍准确；没有 SDK、共享 API、前端或管理手册消费本批接口。Cargo 已包含两包，本批不新增安装或调度入口，不影响 system-config 直接依赖 etcd 的规划。

未执行全 workspace 测试、完整 buckyos-build.py、在线 Zone DV 或真实多 OOD 验收。此次验证不代表跨机网络分区、长期容量、大数据快照或真实磁盘满验收。幂等不是永久 exactly-once；分页没有跨请求 MVCC，持续 meta 写入可能导致反复重新遍历，游标不得跨集群使用。去重记录尚未做 GC。

下一步按既定顺序处理确定性去重 GC、业务 retention/消费水位、索引同步回收和低磁盘背压，再推进阻塞 IO 与大快照资源预算。安全传输、系统凭据供应、正式 reader 与多 OOD 验收仍是系统启用前置条件。
