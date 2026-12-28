# demo CPU 优化 TODO（RBAC 策略与鉴权缓存、kRPC 客户端复用）

2026-12-07 · 待评审，已按当日 review 修订。建议先让 scheduler 生成顺序稳定的 RBAC 策略（第 0 项），这是鉴权缓存命中率的前提。随后在 RBAC 库缓存单主体判定结果，在 kRPC 共享 `reqwest::Client`。这两项改的都是共享库，对所有服务生效，可以独立验收。第 3 项合并 `msg-center` 单次请求内的重复配置读取。

按下面的基线估算，第 1、2 项合计约省单核 6%：鉴权约 3%，HomeStation 建客户端约 2.8%。整机负载约为单核 120%，这几项只覆盖其中一小部分，其余见“评审取舍”最后一条。

## 现场基线

`demo.buckyos.io` 有 2 个 vCPU，12 月 7 日 09:36 UTC 从 `261201` 切到 `261206`（BuckyOS `3cdfa0df3`，HomeStation 带兼容补丁 `52dca6100`）。升级前清晨整机 CPU 平均 59.8%，当日 12:00–18:20 为 60.1%。以下数据用于定位当前开销；旧进程的独立 CPU 历史不足以量化这次升级的增幅。

| 观察项 | 线上测量 | 对优化的意义 |
| --- | --- | --- |
| 进程 CPU，连续 310 秒 | HomeStation 平均占单核 7.94%，最高一个 2 秒窗口为 94.5%。`system_config` 平均占单核 7.07% | 分别看 HomeStation 峰值和配置服务每千次请求的 CPU 秒数 |
| 单主体鉴权 `enforce_subject` | 35 秒内 2,310 次。CPU 时间均值 0.48 ms、中位数 0.43 ms、P95 0.93 ms。经过时间 P95 3.36 ms | 整个函数约用 1.1 CPU 秒，约占单核 3%。该计时从进入函数开始，外围锁等待和 JWT 验证另计 |
| RBAC 策略重写 | scheduler 当前日志（14:53 起）写了 473 次 `system/rbac/policy`，约每 34 秒一次。相邻两版排序后完全相同。`system_config` 自 15:32 起重建 Enforcer 404 次。其他服务鉴权前会同步策略，也跟着重建：自 09:36 起 msg-center 1,030 次，aicc 21 次，nfs_server 26 次 | 每次重建都会清空第 1 项的结果缓存。用 demo 的实际策略（771 行，68,445 字节）在本机 release 下测，一次重建约 1 ms CPU，本身不贵 |
| 配置读取，18:19–18:24 UTC | 9,423 次 GET、2,239 次 LIST。按每次检查 App 和用户推算，23,324 次单主体查找只有 913 个不同的键。同一窗口内 Enforcer 重建 8 次 | 按原顺序回放，策略不变时命中 22,411 次（96.1%）。按实际 8 次重建清空缓存，命中 18,132 次（77.7%），实际求值从 913 次增至 5,192 次。上限取 1,024 与 4,096 的结果相同，窗口内没有发生淘汰 |
| HomeStation 与消息中心的通信 | 80 秒内向本机 `msg-center` 新建 371 个 TCP 连接。另一个 40 秒窗口内完整读取系统 CA 包 181 遍，共 30.3 MB。617 个用户态 CPU 样本中 214 个落在 OpenSSL | 访问 msg-center 走本机 http，没有 TLS 握手。OpenSSL 样本来自每次新建 `reqwest::Client` 时加载 CA 包，共享客户端后应接近 0 |
| 整机，19:28 UTC 起 20 秒 | 空闲 26.7%，用户态 41.4%，内核态 30.7%。每秒约 220 次 fork/clone（含线程创建），约 7,200 次上下文切换。HomeStation 23.8%，system_config 8.8%，msg_center 8.4%，前 20 个进程中有 10 个 opendan，合计约 22% | 本 TODO 不处理内核态时间和 opendan 负载，见“评审取舍”最后一条 |

当前版本已复用 Rhai 匹配表达式和编译好的正则。成本来自按优先级走策略，以及一次成功读取要分别检查 App 和用户。以默认策略下 `msg-center` 代表 OOD 读取普通用户文档为例，两个主体分别在第 56、46 条规则命中，合计约 102 次匹配。十月已完成的正则缓存和 Enforcer 重建优化可作为回归基线。[默认策略](../src/kernel/buckyos-api/src/rbac_config.rs) · [前次优化记录](done/system-config-msg-center-cpu-todo.md)

## 0. scheduler 生成顺序稳定的 RBAC 策略

- [x] `update_rbac` 遍历 `scheduler_ctx.specs.values()` 生成 `g, system:<id>, kernel` / `g, app:<id>, app` 等行。`specs` 和上方的 `nodes` 都是 `HashMap`，每轮顺序不同，与现有策略逐字比较不相等，于是每轮都写入。改为按键排序后遍历；内容未变时不写入。[策略生成](../src/kernel/scheduler/src/system_config_agent.rs)
  > 12-07 已实施未提交。另有第三处：只读 Agent 的 `read_only_apps` 是 `HashSet`，有两个以上时 `deny` 行的顺序也会变，已改为 `BTreeSet`。三处都只产生 `g` 行和各自主体的 `deny` 行，排序不改变任何判定。
- [x] 加测试：同一组 specs 和 nodes 以不同插入顺序构造两次，生成的策略文本相同，第二次不产生写入。
  > `policy_text_does_not_depend_on_map_order`（3 个只读 Agent、12 个 spec、3 个节点，各构造 8 次）。修复前失败，修复后 `cargo test -p scheduler` 连跑 5 次全过。`model_pass_test` 的两份 golden 记录了这个问题：“stop notes”“start notes”“start idle”“uninstall pad”四轮各写了一次内容相同的策略，已重新生成，只少了这 8 处写入，其余不变。
- [ ] 部署后在 demo 上确认：scheduler 日志不再每轮出现 `will update system/rbac/policy`；`system_config` 的 `exec_tx touched security config` 和 msg-center 的 `rbac enforcer rebuilt for changed policy` 只在策略真正变化时出现。scheduler 每次写入时整份策略打一条 INFO 日志（约 5.6 MB/小时），修复后也随之消失。
  > 12-07 本机 Zone 已确认，demo 未部署。重启后 scheduler 只在启动时写了 1 次（策略确有变化），之后 5 分钟内 0 次，`exec_tx touched security config` 和 msg-center 的重建也是 0 次；改前同样 5 分钟各 9 次。

## 1. RBAC 库缓存单主体判定结果

- [x] 在 `AppliedEnforcer` 中加一个有上限的结果表。键为实际传给 Casbin 的 `(subject, res_path, op)` 原值，值为 allow 或 deny；求值出错不缓存，沿用原有错误处理。上限先取 4,096（913 个键的数倍余量，内存不到 1 MB），满了整表清空，不需要 LRU。不用 Casbin 的 `CachedEnforcer`：它以参数的 64 位哈希为键，鉴权结果应以原值为键。[RBAC 实现](../../buckyos-base/src/rbac/src/lib.rs)
  > 12-07 已实施未提交（buckyos-base）。App、用户、sudo 三个主体都先查表。另加 `enforce_stats()`，每 10,000 次查找打一条 INFO 日志 `rbac result cache:`，记录查找、命中、求值、条目数、整表清空和 Enforcer 构建次数。
- [x] 对所有调用方默认开启，不加开关：判定只取决于模型、策略和三元组，现有匹配函数（keyMatch3、keyGet3、regexMatch、g）不读时间或外部状态。新 Enforcer 安装时，缓存随 `AppliedEnforcer` 一起替换，`create_enforcer` 和 `apply_enforcer_policy` 不必各自处理。`enforce` 全程持有 `SYS_ENFORCE` 锁，缓存不另加锁。JWT 验证、App 和用户两次判定、sudo 的适用条件仍逐请求执行。[配置服务鉴权与策略刷新](../src/kernel/sys_config_service/src/main.rs)
  > 按此实施，调用方没有改动。
- [ ] 在同一组请求上逐条对比启用与关闭缓存的结果。覆盖同一路径由不同 App、不同用户访问，普通身份与 sudo，以及预热后撤权、授予及移出角色组。策略更新成功返回后的首个请求须看到新结果。再用高基数路径确认上限生效。记录命中率、实际求值次数、每千次读取的 CPU 秒数和读取延迟 P95；第 0 项部署后，demo 上的命中率应接近 96%。[已有 RBAC 回归用例](../../buckyos-base/src/rbac/tests/policy_cache.rs)
  > 只剩 demo 上的命中率。`policy_cache.rs` 新增两个用例。`result_cache_follows_every_policy_change` 的请求组是 4 用户 × 4 App × 8 路径 × 读写 × 普通/sudo，经过五个策略阶段（授予、App 移出 `app` 组、用户移出 `users` 组、恢复，交替用 `create_enforcer` 和 `apply_enforcer_policy` 安装），逐条与不带缓存的 Casbin 比对。每次安装后的首个请求须看到新结果，第二遍全部命中；重新应用相同文本不清表。`result_cache_is_bounded` 用 5,000 个不同路径确认整表清空和重新求值。
  > 回放 demo 18:19–18:24 UTC 的 11,662 次读取（823 行策略）：不重建时命中 96.1%，求值 913 次，没有整表清空；按实际 8 次重建为 77.7%。鉴权 CPU 从每千次读取 0.097–0.120 秒降到 0.0046 秒，读取的 P95 从 134–152 µs 降到 44.9 µs（约 7.8% 的读取至少有一个主体未命中，P95 落在其中）；新旧判定逐条一致。回放本机 Zone 1 小时（26,962 次读取、243 个键）：不重建时命中 99.3%，P95 从 107.6 µs 降到 0.3 µs。
  > 本机 Zone 部署后，重启后的前 10,000 次查找命中 88.2%，含预热和启动时那 1 次策略变化；下一个 10,000 次命中 99.1%。`system_config` 处理的请求量与改前持平（GET 1,550→1,532，LIST 605→623），5 分钟平均 CPU 从单核 1.04% 降到 0.56%，每千次请求从 1.45 降到 0.78 CPU 秒。

## 2. kRPC 共享 `reqwest::Client`

- [x] `kRPC::new_with_timeout` 每次都新建 `reqwest::Client`。runtime 里除 system_config 客户端（进程内缓存）外，`get_*_client` 每次调用都会走到这里，HomeStation 查联系人只是最明显的一处。改为进程内共享：普通 JSON 传输一个，S2S（禁用重定向）一个，超时改用 `RequestBuilder::timeout` 按请求设置。每次创建短会话仍取当前 token，序列号和 trace 上下文留在各自的 kRPC 会话中。[kRPC 传输实现](../../buckyos-base/src/kRPC/src/lib.rs) · [runtime 客户端构造](../src/kernel/buckyos-api/src/runtime.rs) · [HomeStation 联系人调用](../src/frame/homestation/src/contacts.rs)
  > 12-07 已实施未提交（buckyos-base）。两个客户端各放在一个 `OnceLock` 里，都开 60 秒 TCP keepalive，每个主机最多保留 10 个空闲连接；`kRPC` 记下自己的超时，`post_plain_json` 和 `post_s2s` 按请求设置。共享有一个前提：进程里并存的 tokio runtime 都必须一直被驱动，否则在它上面建的池连接被别的 runtime 取走后，请求会一直卡到超时。现有常驻的 runtime（aiworkspace 的 `aiws-objects`、control-panel 的 `cp-ndn-download`）都一直在驱动；其余临时 runtime 用完即销毁，连接随之关闭，不会被复用。
- [ ] 以 HomeStation 为主验收，另抽查 msg-center 或 control-panel。用同样的关注关系和 feed 拉取频率，对比冷启动与预热后的 CA 文件读取数、到消息中心的新连接数、HomeStation 平均 CPU 和 2 秒峰值；预热后 OpenSSL 样本应接近 0。客户端里没有凭据（token 在 kRPC 会话内，未开 cookie），token 轮换和两个身份并发只需回归确认。
  > 剩 demo 上的 CA 读取数和 OpenSSL 样本：本机服务以 root 运行，没有 root 权限，strace 和 perf 都跑不了。测试工具中 reqwest 的 features 与 buckyos 相同（含 OpenSSL）。改前 200 次调用打开 CA 文件 400 次、新建 200 个连接，每千次调用 16.7 CPU 秒；改后 CA 只读一次，200 次调用用 3 个连接，2,000 次用 6 个，每千次 0.05 CPU 秒。
  > 本机 Zone 改前改后各采 5 分钟，新连接数：task-manager 241→2，msg-center 56→2，system-config 181→145。HomeStation 平均 CPU 从单核 0.29% 降到 0.15%，2 秒峰值从 13.9% 降到 2.5%；msg-center 平均从 0.37% 降到 0.29%。system-config 剩下的新连接约六成没有发 HTTP 请求，是端口探测；其余大半来自 mediadv 容器里的 opendan，镜像 `local/aios-test` 是 11-25 构建的，还是旧 kRPC，这次没有重建。token 轮换和两个身份并发见下一项的测试。
- [x] 覆盖连接复用带来的新失败方式：msg-center 重启后，以及服务端先于客户端（reqwest 默认空闲 90 秒）断开空闲连接时，下一次调用仍须成功。
  > 新增 `kRPC/src/shared_client_tests.rs`，服务端是手写的 keep-alive HTTP/1.1 服务。覆盖五种情况：20 个短会话共用 1 个连接；alice、bob 两个 token 各 32 个并发调用，互不串号，之后的顺序调用不再新建连接；同一个共享客户端上，100 ms 和 5 秒两种超时各自生效；服务端空闲 100 ms 后主动断开，下一次调用新建连接并成功；服务端在同一端口重启后，调用仍成功。

## 3. msg-center 合并单次请求内重复的 owner 文档读取

- [x] 在 `msg.list_mailboxes`、`notify.list` 的 Agent 归属检查中，按实际 `owner_user_id` 复用同一 RPC 已从 `users/<owner>/doc` 解析出的 DID。继续核对 Agent spec 声明的 owner 与该账户 DID。缺失文档、身份不一致及查询错误各自沿用原有处理。请求内缓存在外层 `RequestScopedVerifier`，而 `account_owns_agent` 由内层的 `zone_agent_spec` 调用，需要直接读写请求内缓存或调整调用层次。两边对缺失文档的处理不同：`resolve_user_did` 报错，`account_owns_agent` 返回 false，不要混用。[请求内身份缓存](../src/frame/msg_center/src/owner_session.rs) · [Agent 归属校验](../src/frame/msg_center/src/zone_agent.rs)
  > 12-07 已实施未提交。`zone_agent.rs` 拆出 `account_did`，`account_owns_agent` 改为调用它。`owner_session.rs` 的 `zone_agent_spec` 改成自由函数：先查请求内缓存的 `user_dids`，没有才读文档，读成功后写回；`resolve_user_did` 读写同一张表。只共享成功读到的 DID：文档缺失或无效时，Agent 不计入（打 warn），`resolve_user_did` 照旧报错，两边各读各的。
- [x] 对同一 Agent 的空邮箱轮询统计配置 GET，同一次 RPC 内读取同一 owner 文档应由两次降为一次。覆盖归属匹配、归属不匹配、账户文档缺失，以及两次 RPC 之间发生归属变化。
  > `test_notify.rs` 新增两个用例，用 `CountingSource` 计配置读取次数（它从测试模块挪到了 `zone_agent::test_support`）。`agent_poll_reads_the_owner_document_once_per_rpc` 依次覆盖：归属匹配；spec 的 owner 改成 bob，邮箱被拒；改回；文档缺失，两个 RPC 都报错。每个 RPC 读 1 次，不在请求作用域内则读 2 次。`agent_owner_check_and_account_lookup_share_one_read` 覆盖两个方向的复用，以及文档缺失或无效时不混用。本机 Zone 同样 5 分钟，msg-center 读 `users/devtest/doc` 从 180 次降到 100 次，其余用户不变。

## 评审取舍

1. **第 0 项先做，可以单独部署验证。** 不做它，第 1 项在 demo 上的命中率约 78%；做了约 96%。它同时去掉每 30 多秒一次的 53 KB 配置写入和各服务的 Enforcer 重建。
> 同意
2. **第 1、2 项改共享库，不设开关。** 两项都在 buckyos-base（`rbac`、`kRPC`），所有服务一起受益；验收以 system_config 和 HomeStation 为主，其他服务跑回归。
> 好
3. **第 1、2 项可并行，分别复测。** 第 3 项单独统计减少的 RPC。对比时保持请求组合、权限策略、Agent 数和日志级别一致，并覆盖完整的 5 分钟关注拉取周期。
> 好
4. **配置 RPC 仍高时，再评估两个调用方。** 同一 5 分钟窗口中，`local-models` 产生 774 次配置 GET/LIST，其中 558 次用于列举用户 App。`control-panel` 读取 `system/install_settings` 191 次。可分别评估模型安装事件触发扫描、同一次 Agent 列表请求内复用模板解析。[模型枚举](../src/frame/local_models/src/control.rs) · [Agent 模板查询](../src/frame/control_panel/src/agent_mgr.rs)
> 好
5. **不在本轮范围，另立项。**
   - reqwest 的 OpenSSL 后端：buckyos 自己只开了 rustls，但 cyfs-gateway 工作区声明 reqwest 时没有关默认 features，`bns-evm`、`cyfs-gateway-api` 由此把 native-tls（OpenSSL）带进所有服务，`ClientBuilder::new()` 默认选它。第 2 项做完后它不再是热点；去掉默认 features 属于 cyfs-gateway 的改动。[cyfs-gateway 依赖声明](../../cyfs-gateway/src/Cargo.toml)
   - 整机其余负载：内核态 30.7%、每秒约 220 次 fork/clone、10 个 opendan 合计约 22%，需要单独分析来源。同次采样还看到一个 opendan 进程下有 24 个未回收的 chrome 僵尸进程，不占 CPU，但说明子进程没有被 wait。

## 实施与验证记录（12-07）

- **未提交的改动。** buckyos-base 有 `src/rbac/src/lib.rs`、`src/rbac/tests/policy_cache.rs`、`src/kRPC/src/lib.rs`，以及新增的 `src/kRPC/src/shared_client_tests.rs`。buckyos 有 msg_center 的 `owner_session.rs`、`zone_agent.rs`、`test_notify.rs`，以及 scheduler 的 4 个测试文件。第 0 项已在 5578aa98d 提交。
- **测试。** `cargo test -p rbac` 通过，release 下加 `--include-ignored` 8 个全过；`-p kRPC` 通过。`-p system_config`、`-p homestation`、`-p task_manager`、`-p buckyos-api` 全过。`-p scheduler` 连跑 5 次全过。scheduler 原来有 2–3 个用例时好时坏：多个测试并行改同一个进程级 Enforcer，换回原来的 rbac 也一样。现在这 4 个用例都持有 `RBAC_ENFORCER_TEST_LOCK`（`system_config_agent.rs`，仅测试）。`-p msg_center` 有 3 个用例时好时坏，与本次无关：两个 `group_remote` 用例换回原来的 kRPC 也是 6 次里失败 4 次，`post_send_wakes_the_delivery_pump` 只在并行时失败，单跑通过。
- **本机 Zone 的验证方式。** HEAD 带着 ver0 清理（2a093f344），本机 Zone 的数据早于 ver0，部署 HEAD 后有 5 个服务拒绝启动。因此本机用的是 1be9f3f44（buckyos-base 11a1f26、cyfs-ndn a4fb768）加上本 TODO 的改动和第 0 项，在单独的 worktree 里构建，只替换了二进制。上面“本机 Zone”的数据都在这个版本上测得。demo 已是 ver0 之后的版本，部署时要用 HEAD 构建。
