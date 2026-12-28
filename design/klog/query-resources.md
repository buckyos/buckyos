# klog 查询预算与大状态资源基线

## 查询契约

业务查询现在同时受返回条数、扫描行数、扫描字节数、响应字节数和执行时间约束。超出任何资源预算返回 `QUERY_BUDGET_EXCEEDED`、`retryable=false`；REST 状态为 422，JSON-RPC 保持 HTTP 200，并在 error.data 中返回同一错误码。不会返回部分成功页面、空页或假的结束游标。

调用方应缩小 ID 范围、使用 source/level 索引、减少页大小，或由管理员根据测量调整配置。重复发送原查询不会自动解决预算不足；单条记录本身超过响应预算时，减少 limit 无效，需要管理员调整预算。日志、meta、CAS 和游标字段没有改变；预算拒绝不修改数据、全局 revision 或游标。内部 Raft apply、retention/GC、快照与恢复不用业务查询预算，不会因为业务读预算不足而触发 Raft Fatal。

daemon 的 TOML 配置：

```toml
[storage.query]
max_scan_rows = 10000
max_scan_bytes = 33554432
max_response_bytes = 4194304
timeout_ms = 1000
```

未配置的项使用上述默认值。合法范围分别是 1–1000000 行、1 KiB–512 MiB 扫描字节、1 KiB–64 MiB 响应字节、1–10000 ms；非法配置拒绝启动。纯环境配置入口对应 `KLOG_QUERY_MAX_SCAN_ROWS`、`KLOG_QUERY_MAX_SCAN_BYTES`、`KLOG_QUERY_MAX_RESPONSE_BYTES`、`KLOG_QUERY_TIMEOUT_MS`，沿用已有文件配置/环境配置选择规则。集群节点应配置一致的策略；强一致查询转发到 Leader 后使用实际执行节点的扫描预算，转发节点仍检查自己的响应预算。

## 计量与取消边界

- RocksDB 正序/倒序、全量/source/level 索引遍历都检查预算。每个候选索引或数据行计一次扫描，索引键/值和随后取回的原始数据共同计字节。过滤不命中的数据同样计入；字节检查发生在反序列化之前。边界/缺失索引记录也计入实际访问，不把返回条数误作扫描量。
- 迭代器或点查已经取回一个值后才能知道其长度；超限值不会反序列化或加入结果，但可能发生一次额外取值。这里限制的是应用侧逻辑扫描，不是 RocksDB 的磁盘块读取、压缩解码、页缓存或一次原生调用的硬内存配额。
- 内存测试后端按访问记录的 JSON 字节计量，筛选后只保留有界引用，再排序、截断和复制。它没有生产 RocksDB 的索引成本，不能用其耗时作生产基线。
- 响应预算以 JSON 编码后的 UTF-8 字节计量，包括转义、字段名、数组、retained_through/revision/next_cursor；额外预留 128 字节覆盖 JSON-RPC 固定外壳和 u64 ID，不含 HTTP 头。逐项使用计数 writer，不先生成一份完整 JSON 字节缓冲区；构造最终响应后再检查完整对象。只限制记录原始字符串长度不足以覆盖 JSON 转义。
- meta 列表仍在同一 mutation 锁下检查 revision、读取页面。为了判断 has_more 额外预读一条，这条计扫描字节但不计输出字节，返回前移除；只有实际存在下一页才生成游标。超大下一项不会阻挡能正常返回的本页，但它自己的页面仍会按预算拒绝。
- 时间预算从 manager 接受查询开始，包含等待读额度/mutation 锁和后台遍历；不包含此前的 Raft 一致性屏障、网络转发以及最终 HTTP 编码/传输。排队超时不会派发新任务。调用方 future 取消或超时后设置共享取消标志，已派发任务在下一次遍历检查退出，退出前仍持有原锁和额度。
- 单次原生 RocksDB 调用不能强制打断。网络断连也不保证立刻取消 handler；时间预算提供额外边界。返回预算错误不是内核级实时保证，快照/恢复使用独立的资源预算，见 [流式快照设计](snapshot-streaming.md)。

这些改动不改变持久库、快照 envelope、Raft 命令或 identity 格式，仍使用内部格式 4、identity 1。新增的是本地配置与非重试错误码。

## 大状态测量入口

复用现有 `klog_bench resource` 与统一验证入口，不增加第三方依赖。`validation.toml` 中 `resource-20000`、`resource-100000`、`resource-500000` 是手动基线场景，常规 `--suite all` 不运行它们；显式选择 `--suite resource` 或指定场景才执行。RSS 采样目前要求 Linux，其他平台明确记为未执行。

在仓库根目录运行：

```bash
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_validation.py --suite resource --timeout 600
```

单次可调整数据规模，在 `src/` 运行；两个输出路径必须尚不存在：

```bash
cargo run --offline -p klog_daemon --bin klog_bench -- resource \
  --entries 100000 --meta-entries 1000 --payload-bytes 1024 --seed 1 --iterations 5 \
  --work-dir target/klog-resource-custom --report-json target/klog-resource-custom.json
```

现有 GCC 15/RocksDB 编译环境需设置 `CXXFLAGS='-include cstdint'`。默认是 debug 构建，报告明确标识；需要发布构建测量时可给 Cargo 加 `--release`，结果不能与 debug 数值混用。选择实际数据盘存放产物，避免把 tmpfs 的表现误当作磁盘恢复性能。

固定随机种子生成独立的 ASCII 内容，每批最多 256 条写入状态库，另有 1000 个 meta key；使用生产的 BackupEngine 快照模式和同步写。参数上限控制为 2 GiB 逻辑 payload，不代表包含快照副本和归档后只占这些空间。该入口绕过 Raft、网络与业务去重播种，测量对象是单进程状态库；它也未覆盖 daemon 外层 SnapshotManager 的归档落盘、Raft 日志库和网络缓冲；不是整集群吞吐、幂等去重容量或故障恢复时间认证。

记录阶段包括播种、百条普通查询、全量/source/level 三类无命中稀疏查询、快照构建、安装恢复、恢复校验。查询报告含延迟直方图、扫描行/字节、返回字节和预算错误；恢复后分页逐条比较所有日志，并逐 key 比较所有 meta，同时核对 next_log_id，不能仅凭最大 ID 相同通过。

资源每 100 ms 及阶段边界采样：RSS、目录文件逻辑大小、按 inode 去重的分配块大小、`.snapshot-work` 的逻辑大小；另记录操作系统提供的整个进程 VmHWM。阶段采样峰值是下界，不能据此声称捕获所有瞬时尖峰；共享硬链接的逻辑大小也不能直接当作新增磁盘占用。报告记录 CPU 型号、总内存、构建模式、规模、种子和测量口径。宿主机负载和文件系统仍影响结果，不能直接制定生产 SLO。

结果继续遵循 [统一验证契约](validation.md)：缺失资源采样、未完成查询或恢复比对失败都不能通过。失败保留 state/，通过后保留报告、清理大数据库；直接使用二进制时保留自选 work-dir。后续流式归档与 generation 恢复沿用相同数据配置进行对比，新增共享预算峰值/释放检查及候选 generation 空间采样，保持原子安装语义，见 [流式快照设计](snapshot-streaming.md)。

## 对应实现

- `src/kernel/klog/src/state_store/query_budget.rs`：限额、计数 writer 和取消标志。
- `src/kernel/klog/src/state_store/{store,rocksdb,memory}.rs`：预算传播、遍历和 meta 预读。
- `src/kernel/klog/src/service/mod.rs`、`error.rs`、`rpc/server.rs`：错误及响应边界。
- `src/kernel/klog_daemon/src/config.rs`、`main.rs`：节点配置。
- `src/kernel/klog_daemon/src/bin/klog_bench/resource.rs`：数据生成、资源采样与恢复校验。
- `src/kernel/klog/src/test/query_budget.rs`、`src/kernel/klog_daemon/tests/query_budget.rs`：后端及真实三节点回归。
