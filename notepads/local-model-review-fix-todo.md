# 本地模型 Review 修复 TODO

日期：2026-12-04。代码基线 buckyos `53171995d`，websdk `80e7333`，cyfs-ndn `9b64939`。状态：未实施。

来源：12-04 对本地模型八个提交（`82fb52479`、`4938aea9e`、`bd47a86d2`、`f62efe3fa`、`cc7f698ce`、`8950929e2`、`cdf2995c0`、`f120f2cc1`）的 review，按三条线看：用户（选、装、在 AICC 里可见、在任务里用）、运维（引擎和权重的构建、打包、上传、发布）、内核（调度器怎样启动一个模型实例）。

推理引擎的扩展包 12-04 由 `ext-llm` 改名为 `ext-model-loader`（目录 `publish/exttool/ext-model-loader/`，工作流 `ext-model-loader.yml`，版本从 1.0.0 重新开始），本文按新名字写；旧的 notepad 和提交说明里仍是 `ext-llm`。

相关文档：[本地模型](../design/aicc/local_models.md)（下称“设计文档”）；[第一期 TODO](local-model-runtime-todo.md)；[第二期 TODO](local-model-phase2-todo.md)（§10.7 是 DV 发现的问题）；[PIKG 冻结 TODO](pikg-freeze-installer-ui-todo.md) 的 M20。

## 0. 给执行者（CodeAgent）

- 文中的代码路径在本仓库的 `src/` 下（`.github/`、`publish/` 除外），行号是基线上的，动手前以代码为准。`websdk:` 指同级的 `buckyos-websdk/cli`，`ndn:` 指同级的 `cyfs-ndn/src/ndn-toolkit`。
- 每项标了**核对状态**：
  - **已核对**：review 时读代码确认过，可以直接修。
  - **待核对**：review 报出、没有逐行确认。先按“复现”一行确认；不成立就在本文写一句结论、勾掉，不要改代码。
- 每项先写一个修复前失败的测试，再改代码。
- **§1 的裁决没定之前，不做依赖它的项**（各项写了依赖）。
- 每项完成时：
  - 跑相关的测试（在 `src/` 下）：
    - `cargo test -p local_models -- --test-threads=1`
    - `cargo test -p node_daemon model_runtime -- --test-threads=1`
    - `cargo test -p scheduler -- --test-threads=1`（改了通用路径要重录 golden 时用 `UPDATE_SCHEDULER_GOLDEN=1`，并说明原因）
    - `cargo test -p buckyos-api local_models -- --test-threads=1`
    - `cargo test -p control_panel -- --test-threads=1`
    - `cargo test -p aicc -- --test-threads=1`
    - Desktop 在 `src/frame/desktop` 下跑 `pnpm check` 和相关的 e2e
  - 改设计文档里受影响的段落；按 AGENTS.md 检查 `buckyos_admin/references/providers.md`（改了用户可见的行为时）。
  - 在本文 §7 记一行：提交号、改了什么、跑了什么。
- 不做旧版本兼容（AGENTS.md）。

## 1. 要 owner 先定的

| 编号 | 问题 | 建议 | 依赖它的项 |
| --- | --- | --- | --- |
| D1 | 新 Zone 里装好的本地模型谁都用不了：没有价格，被判为 `unpriced`（`frame/aicc/src/service/inference.rs:224`）；没有策略，回 `resource_not_permitted`。第二期 §10.7 第 13 条，至今没处理 | `local-models` 在模型 App 装好、填好 `model` 段以后，用 `price.update` 给 `exact:<served_name>@local` 定 0 价（已有价格项就不动），并让 owner 可见。这仍然是“显式配 0”，只是由系统代配。备选：保持现状，只在模型页提示“去价格页配置” | U9 |
> 按你的建议，我记得没有价格的意思就是免费？
| D2 | AICC 对 `local` 的 503 会在同一个模型上再重试一次（`frame/aicc/src/error/mod.rs:550`、`frame/aicc/src/execution/mod.rs:1939`）。本地回 `model_load_timeout` 时已经等了 840 秒，重试再等一轮，超出 900 秒的预算；永久性的 `insufficient_memory` 也会被重试 | 做成通用规则，不为 `local` 加专用逻辑：带 `Retry-After` 且大于 `MAX_SAME_MODEL_RETRY_DELAY` 的错误不在同一个模型上重试，改为换候选；`provider_code` 是 `insufficient_memory`、`model_load_timeout` 的不重试。要回归 AICC 的快照 | U10 |
> 按你的建议
| D3 | ext-model-loader 的新版本怎么到达已经装好的 Zone。这是 M20 的通用问题（`kernel/buckyos-api/src/ext_tools_install.rs:993` 的 seed 只装没有安装记录的包）。本地模型这边更急：引擎的启动参数写在 node_daemon 里，随系统升级；引擎二进制在 ext-model-loader 里，不随系统升级 | 先做 O1 的最小保护，不依赖这条裁决；升级通道按 M20 的方案（设置页提示、管理员确认后从种子安装）一起做 | O1(d) |
> 按你的建议，这个领域更新很快的，更新一定要顺畅(估计是所有ext tool里更新最频繁的)
| D4 | `local-models` 命名空间上线签发后的信任范围：`vouched()` 接受任何受信的发布者（`frame/control_panel/src/model_apps.rs:59`），`parse_model_app` 不限制 DID、所有者和 URL（`frame/local_models/src/feed.rs:46`）。管理员为 AICC 订阅信任的发布者，就能替换官方模型的权重，交给以 root 运行的引擎解析 | `parse_model_app` 要求 AppDoc 的 DID 是 `did:bns:*.buckyos`、所有者是 `did:bns:buckyos`、`source_url` 的前缀在白名单里；这个命名空间只认官方发布者。上线签发之前做完 | O5 的 URL 检查 |
> 按aimeta的复用底层的更新机制

### 1.1 结论（12-04）

- **D1：按建议，已定。** 没有价格不等于免费。`unpriced` 的模型对调用者不可用：逻辑路由不选它，直接调用返回 `resource_not_permitted`，`details.reason = "unpriced"`（`design/aicc/aicc_user_policy.md` §3 “状态”）。只有写成 0 价（或 0 系数），状态才是 `free`。价格和可见两件事都由系统代做，见 U9(a)。
- **D2：按建议，已定。** U10 可以做。
- **D3：走 `local-models` 订阅，已定（12-04）。** owner 要求更新一定要顺畅；M20 的种子方案要等系统发布，达不到。ext-model-loader 的新版本作为 `local-models` 命名空间里的一项配置发布，Zone 拿到后自动安装，不等管理员确认。签名、信用、防回退、预装兜底都用 config_feed 现成的，和 D4 一样复用底层机制。做法见 O12。M20 仍是其它扩展包的通用方案，ext-model-loader 不走它。O1 的 (a)(b)(c) 不依赖 O12，照常做。
- **D4：复用 config_feed 的信用表，已定；原建议不做。** `local-models` 和 `aicc` 一样，信哪个发布者由信用表按领域决定（`design/arch/config_feed.md` §2）。发布者对这个领域、对 `*` 都没有信用时，它签的快照直接拒收。权重由订阅项里钉住的 `cydir` 核对，从哪个地址下载不影响内容，所以运行时不检查 `source_url`。原建议里 `parse_model_app` 对 DID、所有者、URL 前缀的限制都不做。代价要写进文档：信任一个发布者的 `local-models`（或 `*`），就是允许它给以 root 运行的推理引擎提供输入。还有一个缺口：添加发布者时默认给的是 `*`，见 O11。

## 2. 内核（K）

### K1 高｜`model.load` 和 `keep_loaded` 叫不动空闲的占用者（已核对）

- **位置**：`frame/local_models/src/service.rs:639-655`（`held_from_waiters`）。判断条件是 `rt.waiters > 0 || rt.requesting`，而 `requesting` 只在 `request_load`（`:507-526`）做 CAS 写的那一瞬间为真。
- **问题**：设计文档 §8 写的是“请求在等分配，或者 `model.load`、`keep_loaded` 在申请”，都算有人在等。代码里手工加载和 `keep_loaded` 都不算。
- **场景**：
  - gpu0 容量 11.5 GB。A（6 GB，按需）空闲着占住 gpu0；B（8 GB）被设为 `keep_loaded`，或者管理员点了加载。A 永远不让，B 永远在等。
  - B 的 `requested_at` 更早，按先来先得（`kernel/buckyos-api/src/local_models.rs:915` 的 `plan_activations`），它挡住了 gpu0 上后来的所有申请。一个本来能和 A 并存的 C（4 GB）也激活不了。
  - C 的估算（`service.rs:589` 的 `estimate`）不看排在前面的申请，所以 C 的请求等满 840 秒后得到 `resource_busy`，消息里也不写是谁占着。
  - local-models 重启时，只要同时有 `keep_loaded` 的模型和运行中的按需模型，也会出现。
- **改法**：
  1. “在等”包括 `rt.manual`、`load_policy == KeepLoaded` 且 spec 是 `running` 但实例还没有 started 的模型。
  2. `estimate` 把同一个池上 `requested_at` 更早、还没激活的申请也算成阻塞者，`describe_wait` 写出它们。
- **验收**：`frame/local_models/src/tests.rs` 加三个测试：
  - 空闲的 A 被一个 `keep_loaded` 的 B 请走；
  - 空闲的 A 被一次 `model.load` 请走；
  - C 排在 B 后面时，等待信息写的是 B。

### K2 高｜多节点没有防护（已核对）

- **位置**：
  - `frame/local_models/src/service.rs:844-848`：`scan` 给快照里的每个 OOD 和 Server 节点调 `ensure_node_settings`（`:854`），`rpc.rs:33` 的 `hardware.get` 也会写。
  - `kernel/scheduler/src/scheduler.rs:1118-1134`：有 `model_runtime` 状态的节点都是候选。
  - 入口和探活只连 `127.0.0.1`（`frame/local_models/src/entry.rs:194`、`service.rs:558`）。
  - 权重只在安装节点的 named store 里（`kernel/node_daemon/src/model_runtime/weights.rs`）。
- **问题**：设计文档和第二期 V8 都说不支持多节点，但代码会把模型放到别的节点上。
- **场景**：OOD 没有 GPU，另一台 Server 有 GPU。模型绑到 Server，部署失败（没有权重），每个请求等 600 秒后得到 502。另外，节点是否 Ready 取的是设备自己报的 `info.state`（`kernel/scheduler/src/system_config_agent.rs:56`），已经下线的节点还会占着绑定。
- **改法**：候选节点限定为 `local-models` 实例所在的节点。
  - 调度器侧：在 `schedule_models` 里按 `local-models` 这个 spec 的实例所在节点过滤。
  - local-models 侧：`ensure_node_settings` 只给自己所在的节点建设置，`hardware.get` 对别的节点只读不写。
  - 如果 `local-models` 在多 OOD 的 Zone 里有多个实例，先停下，在本文写明现状，再定取哪个节点。
- **验收**：
  - `kernel/scheduler/src/model_pass_test.rs` 加一例：两个节点，GPU 在不跑 `local-models` 的那台上，模型只能放到 `local-models` 所在的节点；那个节点放不下时不绑定。
  - local-models 的测试：不给别的节点写设置。

### K3 中｜请求之前就已失败的部署看不到，每个请求都等满 600 秒（已核对）

- **位置**：
  - `kernel/node_daemon/src/model_runtime/mod.rs:555`：`start()` 在没部署好时返回 `is not deployed on this node`，但不写节点报告。
  - 部署只在真正尝试时才发布 Failed 报告，尝试之间退避 30 秒到 600 秒（`:45-46`、`:279`、`:393-406`）。
  - `frame/local_models/src/service.rs:340`：`node_failure` 只认 `updated_at >= requested_at` 的报告。
- **场景**：引擎构建下载失败，或者 cache 里的权重丢了。请求到来，spec 置为 `running`，实例被激活；节点每轮 start 都失败，但没有新报告。入口等满 `load_timeout_secs`（600）后回 `engine_failed`：“loading did not finish within 600 s”，然后进入退避；下一个请求重复这一过程。
- **改法**（两处都改）：
  1. `start()` 因为“没部署好”或部署失败而失败时，发布一份 Failed 报告，带部署失败的原因和当前时间。
  2. `node_failure` 对部署类的失败（报告里带部署失败的标记，在 `ModelNodeReport` 里加一个字段，如 `deploy_failed`）不比较时间，入口立刻失败。
- **验收**：
  - node_daemon 测试：未部署时 start 失败会发布报告；
  - local-models 测试：部署失败的报告让请求在一个 tick 内拿到 `engine_failed`，原因带节点给的文字。

### K4 中｜实测内存会来回翻，预留可能被压到实际用量以下（已核对）

- **位置**：
  - `frame/local_models/src/service.rs:998-1020`（`apply_measured`）：只要这次运行服务过请求、当前空闲，就按读数调低 `need_mb`。
  - `kernel/node_daemon/src/model_runtime/mod.rs:48`、`:647-657`：非 macOS 上的 GPU 构建最多 60 秒才重新量一次，local-models 的 scan 则每 10 秒一次。
  - `ModelNodeReport`（`kernel/buckyos-api/src/local_models.rs:525`）没有“什么时候量的”。
- **场景**：Linux CUDA 上的 Qwen3-TTS 0.6B。就绪时读数 2416，原来的 `need_mb` 是 4198。说一句之后，scan 看到的还是就绪时的 2416，于是写 2416；最多 60 秒后节点量到 4198 以上，又写回去。
  - 如果模型恰好在低值的窗口里被卸下，下一次只预留 2416，可能和别的模型被同时激活，第一次合成就内存不够。
  - 每翻一次，都是两次 spec 写和两次节点配置改写。
- **改法**：`ModelNodeReport` 加 `measured_at`。node_daemon 每次量完都写它；`apply_measured` 只有在 `measured_at > last_used_at` 时（读数是在最后一次使用之后量的）才允许调低。
- **验收**：local-models 测试：服务过请求以后，节点的读数如果是使用之前量的，不调低；之后来了一份更新的读数，才调低。

### K5 中｜预留记账（第一条已核对，第二条待核对）

- **运行中实例的增长不入账**：`kernel/scheduler/src/scheduler.rs:1243-1267` 记账时，运行中的实例用的是绑定时的 `alloc.reservations`，`need_mb` 在运行中变大以后不更新。另一个模型会按旧的数字被激活。
  - **改法**：运行中的实例记 `max(alloc 里的量, 当前的 need_mb)`，按原来的池分。
  - **验收**：`model_pass_test.rs` 加一例：A 运行中，`need_mb` 从 4 GB 涨到 7 GB，池 10 GB 时 B（4 GB）不被激活。
- **GPU 模型占用的主机内存不入 mem 池**：实测值是常驻内存加显存（`kernel/node_daemon/src/model_runtime/detect.rs` 的 `measure_process_mb`），全部记在 GPU 池（`kernel/buckyos-api/src/local_models.rs:809` 的 `place_gpu_first`）。
  - 后果一：GPU 模型占用的主机内存从不计入 mem 池。
  - 后果二：12 GB 的卡上，常驻内存加显存略超容量时，下一次绑定会变成 Partial，把整块 GPU 都预留掉。
  - **复现**：先在测试里构造这样的读数，确认会变成 Partial。
  - **改法**：报告里把常驻内存和显存分开（`measured_host_mb`、`measured_gpu_mb`），记账时分别记到两个池。这一条会改 spec 的 `need_mb` 语义，先在本文写方案再动手。

### K6 低｜引擎在就绪后崩溃，local-models 把模型停掉，而不是让 node_daemon 重启它（部分核对）

- **位置**：`frame/local_models/src/entry.rs:204-214`；`service.rs:549`（`engine_unreachable` 把 `ready` 置回 false，之后的请求重新等）；`:729-735`（随后看到节点的 Failed 报告，走 `engine_failed`：spec 写成 stopped，退避 30 秒）。
- **场景**：Linux 上 node_daemon 重启时，`PR_SET_PDEATHSIG` 会带走引擎；macOS 上新的 node_daemon 会停掉旧的引擎（`kernel/node_daemon/src/model_runtime/mod.rs:693-698`）。那一刻在途的请求得到 502，接着模型在退避期内直接失败。
- **复现**：local-models 测试里模拟“就绪后连接被拒、节点报告 Failed”，看 spec 是否被写成 stopped。
- **改法**：如果节点报告的是运行中退出（不是启动失败），不走 `engine_failed`，等节点按原生进程的崩溃退避重启；连接被拒的那个请求退回等待，不直接回 502。

### K7 低｜启动失败后在一轮内再次申请，实例会卡住（待核对）

- **位置**：`kernel/node_daemon/src/model_runtime/mod.rs:556-557`。`start_failed` 只在节点看到目标离开 Started 时才清除（`stop()`，`:675-680`）。
- **场景**：`engine_failed` 把 spec 写成 stopped（`frame/local_models/src/service.rs:529-545`）。如果 node_daemon 还没读到 stopped 的目标，`model.load` 就把 spec 写回了 running（`rpc.rs` 的 load 会清退避），实例一直是 Started，`start()` 每轮都回 “not started again until it is stopped”，而且不写报告。
- **复现**：node_daemon 测试，目标保持 Started，期间 `start_failed` 一直在。
- **改法**：`start_failed` 记下当时 spec 的 `requested_at`；节点配置里的 spec 副本的 `requested_at` 变了就清掉。不过调度器写副本时把 `requested_at` 置成 0（设计文档 §2.4），要先确认还有什么能区分“新的一次申请”。没有的话，改成用 `start_failed` 的时间加一个短冷却期。

### K8 低｜两轮调度可能并发（已核对有并发入口，影响待核对；是通用问题，不只是模型）

- **位置**：`kernel/scheduler/src/install_plan_executor.rs:409` 自己调 `schedule_loop(false, true)`，主循环 `system_config_agent.rs:3476` 也在跑，中间没有锁；写入用 `exec_tx`，没有 CAS。
- **风险**：较早开始、较晚提交的一轮，可能把一个模型实例的目标写回过时的 Started，导致同一个池上两个模型同时运行。
- **改法**：两处共用一把进程内的锁（tokio `Mutex`），一次只跑一轮。先确认主循环和安装执行器在同一个进程里。
- **验收**：如果不好写测试，就在本文写明加锁的位置和理由。

### K9 低｜安装器整写 spec，会覆盖 local-models 刚填的 `model` 段（待核对）

- **位置**：`kernel/scheduler/src/install_plan_executor.rs:726`、`:776`（整写 spec，CAS 只在注册表那个键上）；`:463`（`complete_install_execution` 对 spec 的版本做 CAS）。
- **场景**：local-models 的 `fill` 落在安装执行的中间：要么 `model` 段被覆盖，下一轮 scan 再填；要么后面那次 CAS 失败，安装一直停在 Committed，直到调度器重启。
- **复现**：在 `install_plan_recovery_tests.rs` 里，在两次写之间插一次 spec 写。
- **改法**：按复现结果再定。

### K10 低｜`keep_loaded` 在一次 `engine_failed` 之后丢失（待核对）

- **位置**：`frame/local_models/src/service.rs:540` 清掉了 `manual`；`keep_loaded` 的申请只在启动时和 fill 时排队（`:808-810`、`:829`、`:890`）。
- **改法**：退避结束时，对 `keep_loaded` 的模型重新申请。

### K11 低｜local-models 和调度器对“哪些节点能放模型”判断不一致（待核对）

- **位置**：入口用 `status.enabled`，不看节点是否 Ready（`frame/local_models/src/service.rs:142` 附近）；调度器用 `settings.enabled` 加 Ready（`kernel/scheduler/src/system_config_agent.rs:179` 附近）。
- **场景**：管理员刚用 `device.set` 关掉一个节点，入口还按这个节点估算，请求一直等到超时。
- **改法**：两边都用 `kernel/buckyos-api/src/local_models.rs` 里同一个函数判断。

### K12 低｜引擎端口和 App 声明的端口撞上时，探活会误判（待核对）

- **位置**：引擎端口是 `10000 + 序号 × 16 + 8`（`kernel/buckyos-api/src/local_models.rs:73`），而非 `www` 的服务端口直接取 App 声明的值（`kernel/scheduler/src/scheduler.rs:1331`）。探活只看 HTTP 200（`frame/local_models/src/service.rs:557-563`）。
- **风险**：别的 App 声明了 10024 这样的端口时，local-models 会把它的 `/health` 当成引擎就绪，用引擎的 key 去请求它。
- **改法**：
  1. 只有节点报告了本次运行（`last_start_at` 晚于激活时间）的 starting 或 ready，才去探活；
  2. 调度器拒绝声明 `10000-65535` 中 `≡ 8 (mod 16)` 的端口，或者整体避开 App 端口段。
- **验收**：先查有没有 App 声明这一段里的端口；没有的话，只做第 1 条。

## 3. 用户侧（U）

### U1 高｜部署状态和部署失败在模型页上看不到（已核对，依赖 K3）

- **位置**：
  - `frame/local_models/src/rpc.rs:256-271`（`model_entry`）：只在本地状态是 Failed 时才带节点给的原因。
  - `service.rs:319-338`（`derive_state`）：不看节点的 Deploying 和部署失败。
  - 引擎下载只在硬件面板里显示一个状态和字节数，没有百分比（`frame/desktop/src/app/ai-center/components/models/HardwarePanel.tsx:200-203`）。
- **改法**：
  - `LmModelEntry`（`kernel/buckyos-api/src/local_models.rs`）加节点侧的部署状态：`deploying`（正在下载哪个引擎构建、多少字节）、`deploy_failed`（原因），来自 `ModelNodeReport`。
  - `model.list` 在模型停着的时候也带上。
  - Desktop 的本地模型行显示“准备中（下载引擎 x%）”和“部署失败：原因”，给一个“重试”按钮，调 `engine.select`，设 `detect: true`。
  - datamodel、mock、9 种语言、e2e。
- **验收**：local-models 测试；Desktop 的 datamodel 测试和 e2e，覆盖部署中、部署失败两种状态。

### U2 中｜引擎下载失败一次，后端就悄悄、永久地降级（已核对）

- **位置**：
  - `kernel/node_daemon/src/model_runtime/detect.rs:471-474`：在线项下载失败后 10 分钟内直接报错。
  - `:572-575`：auto 模式下落到下一个候选（CUDA → Vulkan → CPU）。
  - `mod.rs:375-378`（`is_current`）不比较后端，降级后的 Deployed 一直被复用，直到 `detect_seq` 变化。
  - `detect.rs:600-614`（`build_status`）里，CUDA 没有探测结果，状态是 Candidate，仍被报成 `selected`。界面说 CUDA，模型实际跑在 CPU 上。
- **改法**：
  1. 在线项的**下载**失败不往下退，部署按失败处理并退避；只有探测（`--list-devices`）判定构建不可用时才往下退。
  2. Deployed 记下它的后端；`is_current` 发现更好的后端已经可用时（探测通过），重新部署（只在实例停着时）。
  3. `build_status` 的 `selected` 取实际部署的那个后端。
- **验收**：model_runtime 测试：CUDA 在线项第一次下载失败、第二次成功，最终部署在 CUDA 上；中间不会部署成 CPU。

### U3 中｜刚装完马上卸载，会悄悄失败（已核对）

- **位置**：
  - `frame/control_panel/src/app_installer.rs:42`（`WAIT_TIMEOUT_SECS = 45`）、`:491-540`（`wait_for_instances_removed` 把 Deploying 当成活跃）。
  - `kernel/node_daemon/src/model_runtime/mod.rs:748`：后台部署期间（包括下载引擎），不管目标是什么，都报 Deploying。
  - Desktop 不看卸载任务的结果（`frame/desktop/src/app/ai-center/api/local-models.ts:133-136`、`components/models/LocalModelsSection.tsx:197-211`）。
- **改法**：
  1. 目标是停止的模型实例报 Stopped，不报 Deploying（后台部署不算“在运行”）。
  2. 节点配置带 `removal` 时，取消正在进行的后台部署。
  3. Desktop 删除后跟踪卸载任务，失败时在设置区显示错误。
- **验收**：
  - node_daemon 测试：目标停止、部署在进行中时，观察结果是 Stopped；
  - control_panel 测试：卸载一个正在部署的模型实例，不会超时；
  - Desktop e2e：卸载失败时显示错误。

### U4 中｜安装器和命令行不按平台拦（第一条已核对）

- **位置**：`frame/control_panel/src/model_apps.rs:324-350`（`engine_choice`）、`kernel/buckyos-api/src/local_models.rs:1618-1625`（`default_engine_for`）。没有一个选项可用时，回落到这种格式的第一个引擎；装机检查只看内存（`model_apps.rs:310-317`）。
- **场景**：在 Linux 上通过安装链接或 `buckyos` 命令行装 MLX 档，确认页显示 “MLX”，下载约 3 GB，之后永远起不来。
- **改法**：任何节点上这个档都没有可用选项时，`apply_inspect_info` 加一个阻塞原因（例如 `no_engine`，带 `unavailable` 的理由，如 `platform darwin-arm64`），不让提交。
- **另一条**（待核对）：“一个目录模型只装一档”只在界面上拦（`sibling_installed`）。从命令行装第二档，会得到 `qwen3.5-4b-q8_0` 这样的名字，AICC 只读 `id`、不读 `buckyos.catalog`，对不上目录模型。按第一期 P6，要么安装器也拦，要么入口给 `/models` 的 `id` 用目录 id 并解决重名。先在本文写明选哪个。
- **验收**：control_panel 测试：Linux 节点装 MLX 档时，inspect 带阻塞原因。

### U5 低｜权重下载失败或取消后，任务直接消失，下了一半的权重也不释放（已核对）

- **位置**：
  - `frame/desktop/src/app/ai-center/api/local-models.ts:116-131`：`installTasks` 过滤掉了 Terminal 状态的任务。
  - `frame/control_panel/src/model_apps.rs:582-598`：下载失败是可重试的 Acquire 错误。
  - 权重只在卸载和升级时释放（`model_apps.rs:824`、`app_installer.rs:881`、`app_install_deployer.rs:258`）。
- **改法**：
  1. Desktop 保留最近一次失败的模型安装任务，显示原因，带“重试”（已下载的 chunk 会被复用）和“放弃”按钮。
  2. “放弃”和取消调 `release_weights_unless_used`。
- **验收**：control_panel 测试：取消后权重目录和 pin 被释放；Desktop e2e。

### U6 低｜每个引擎上的“检测”按钮会重测整个节点的所有引擎（待核对）

- **位置**：`frame/local_models/src/rpc.rs:102` 把整个节点的 `detect_seq` 加一；节点对每个引擎都跑 `ensure_engine_build`（`kernel/node_daemon/src/model_runtime/detect.rs:669-676` 附近）。Apple Silicon 上点 llama.cpp 的“检测”，也会下载 mlx-serve。
- **改法**：`ModelRuntimeSettings` 按引擎记 `detect_seq`，或者重测时只下载已经部署了模型的引擎。

### U7 低｜硬件探测不是按需开启的，和设计文档 §3、§7 不一致（待核对）

- **位置**：`frame/local_models/src/service.rs:844-848`、`rpc.rs:33`。
- **改法**：做完 K2 以后再看，以代码为准改文档（“`local-models` 给自己所在的节点建设置”）。

### U8 低｜`local` 实例只注册一次（已核对）

- **位置**：`frame/local_models/src/aicc.rs:58-79`，注册成功后就再也不检查。实例被删掉，或者 AICC 那边的 key 变了，之后的 `refresh_models` 会一直失败（指数退避到 300 秒），界面上什么也看不到。
- **改法**：`refresh` 回“实例不存在”或 401 时，重新走 `register`；后者要按当前的 key 更新 AICC 里的实例。

### U9 中｜装了本地模型却用不上，也没有地方告诉用户怎样在任务里用它（D1 已定）

- **现状**：
  - 新 Zone 里装好的模型没有价格、没有可见策略，调用回 `resource_not_permitted`（D1）。
  - AI Center 的路由页可以把某个用途钉到 `…@local`（`frame/desktop/src/app/ai-center/components/usecases/UsecaseModelPicker.tsx`）；`local_first` 和 `strict_local` 只显示、不能改（`frame/desktop/src/i18n/ai-center-routing.ts:43-44`）。
- **改法**：
  - (a) 服务端（B 组）：`local-models` 在模型 App 装好、`model` 段填好以后，用调 `provider.add` 的那个身份（`frame/local_models/src/aicc.rs:45`）做两件事：
    - 用 `price.update` 给 `exact:<served_name>@local` 写 0 价；这一项已有价格就不动；
    - 让 owner 可见：在 `user:<owner>` 层写 Provider `local` 可见；这一层对 `local` 已有设置就不动。

    记下自己写过哪些价格项；卸载模型时只删自己写的、值仍是 0 的那一项。先核对这个身份能不能改价格和策略（都只有管理员能改，`design/aicc/aicc_user_policy.md` §3）；不能就改在 Control Panel 的安装器里做，安装本来就在管理员会话里。
  - (b) 界面（E 组）：模型装好时，在模型页给出“用在哪些用途”的入口，跳到路由页并预选这个模型。是否开放编辑 `local_first` / `strict_local`，另问 owner。
- **验收**：
  - local-models 单测：装好后写了 0 价和可见策略；已有的价格不覆盖；卸载只删自己写的那一项；
  - DV：新 Zone 装一个模型，不进价格页和策略页，直接调用 `<served_name>@local` 成功。

### U10 中｜AICC 对本地 503 的同模型重试（D2 已定）

改 `frame/aicc/src/error/mod.rs` 和 `frame/aicc/src/execution/mod.rs`，做成通用规则，不为 `local` 加专用逻辑：

- 带 `Retry-After` 且大于 `MAX_SAME_MODEL_RETRY_DELAY` 的错误，不在同一个模型上重试，换下一个候选；
- `provider_code` 是 `insufficient_memory`、`model_load_timeout` 的不重试。

加测试：带 `Retry-After: 60` 的 503 不在同一个模型上重试；`insufficient_memory` 不重试。回归 AICC 的快照。

### U11 低｜轮询开销（待核对）

- **位置**：`frame/desktop/src/app/ai-center/hooks/use-local-models.ts:39`、`:82-83`。`model.list` 每 5 秒一次，管理员另有 `hardware.get` 和 `engine.list`；每次都全量扫描所有用户的 spec 和安装记录（`frame/local_models/src/control.rs:241-256`）。
- **改法**：`model.list` 复用 1 秒内的快照（`service.rs:399` 已有）；页面不可见时停止轮询。先量一下有十个用户、五个模型时一次调用花多久。

## 4. 运维（O）

### O1 高｜ext-model-loader 版本和引擎表对不上时，没有任何保护（已核对）

- **位置**：
  - 引擎表的版本写死在代码里（`kernel/buckyos-api/src/local_models.rs:681`、`:695`），只用来显示（`frame/local_models/src/rpc.rs:60`）。
  - `kernel/node_daemon/src/model_runtime/mod.rs:375-378` 的 `is_current` 不看在线项的版本。
  - 在线项缺失时，`build_status` 报“候选、下载 0 字节”（`detect.rs:600-623`），`deploy_options` 照样把它当可用并推荐（`local_models.rs:1549-1556`），部署时才在 `detect.rs:448` 失败。
- **场景**：
  - 系统升级后的 node_daemon 给 llama-server 加了旧版本不认识的参数，而老 Zone 的 ext-model-loader 不会升级（D3），老 Zone 上所有本地模型都起不来。
  - 引擎表引用了一个新的在线项，而 Zone 上的 ext-model-loader 是没有这一项的旧版本（改名前的 ext-llm 1.0.0 就没有 `mlx-serve`），Mac 上仍然推荐 MLX，部署失败。
  - 设计文档 §11 写的“升级引擎不用等系统版本”目前不成立。
- **改法**：
  - (a) 引擎表的每个构建写上它要求的最低在线项版本（或 ext-model-loader 的最低包版本）；node_daemon 在部署和 `build_status` 时比对，不满足就报 `engine_outdated`（附需要的版本），`deploy.options` 标为不可用（`unavailable: engine_outdated`）。
  - (b) 节点的 ext-model-loader 里没有某个构建的在线项时，`build_status` 报不可用（`unavailable: not_in_package`），不报“候选”。
  - (c) Deployed 记下在线项的版本（`build_versions`），版本变了在实例停着时重新部署。
  - (d) 升级通道：D3 定为走 `local-models` 订阅，单独成项，见 O12。
- **验收**：
  - model_runtime 测试：在线项缺失时报不可用；版本变化后重新部署；
  - buckyos-api 测试：`deploy_options` 不推荐 `engine_outdated` 的选项；
  - 设计文档 §11 改写“升级引擎”一段。

### O2 中｜发行构建只按版本号钉 ext-model-loader，只比较文件大小（已核对）

- **位置**：`.github/scripts/ext_tools.py:112-144`。用 HEAD 比大小，不和仓库里的 `publish/exttool/ext-model-loader/ext-manifest.json` 比较，也不核对 sha256。
- **场景**：改了 `ext-manifest.json` 里的地址或 sha256，却忘了升版本，PR 上的 CI 全绿；main 照样发 R2 上同号的旧包，而开发种子（`src/tools/prepare_ext_tools.py`）和 DV 用的是仓库里的新清单，两边测的不是同一样东西。
- **改法**：`resolve_package` 取到 R2 上的发布清单以后，把其中每个在线项的 `url`、`sha256`、`size` 和仓库的 `ext-manifest.json` 逐项比较，不一致就失败，提示“改了清单要升版本”。ext-core、ext-fonts 同样处理。
- **验收**：`.github/scripts/test_ext_tools.py` 加一例：清单和发布不一致时 resolve 失败。

### O3 中｜改了 Rust 侧的引擎代码，不会触发 ext-model-loader 的检查（已核对）

- **位置**：`.github/workflows/ext-model-loader.yml:32-35`，PR 只在 `publish/exttool/ext-model-loader/**` 和工作流本身变化时触发。
- **改法**：PR 的触发路径加上 `src/kernel/buckyos-api/src/local_models.rs`、`src/kernel/node_daemon/src/model_runtime/**`。`test_ext_model_loader.py` 解析引擎表时，不要只认 `LLAMA_BUILDS`、`MLX_BUILDS` 两张表（`test_ext_model_loader.py:26`），按引擎表里的所有构建表来解析。

### O4 中｜构建端和下载服务端算 cydir 的规则可能不一致（待核对）

- **位置**：
  - `build_model_apps.py:161-167` 往下载服务的目录里放文件时跳过点文件（`:165`）；
  - `pikg build --content-dir` 用的是原始的权重目录（`build_model_apps.py:153`）。据报 websdk 的目录遍历（`websdk:modules/pikg_archive.ts:568-622`）不跳过点文件、`*.cyobj` 和 `dirobj.meta`，还跟随符号链接；而 `ndn:src/cyfs_ndn_dir_server.rs` 把这些排除在闭包外。
- **风险**：权重目录里有一个 `.DS_Store` 或 `.cache/huggingface/`，订阅里钉的 cydir 和下载服务给出的就不一样，所有安装都在 Acquire 失败。设计文档 §5.1.1 用 curl 检查的是 PackageMeta 的 id，照样回 200，发现不了。目前六个模型都对得上。
- **复现**：同一个目录里放一个 `.DS_Store`，分别用 `buckyos pikg build --kind model --content-dir` 和 `ndn-dir-serve` 算 cydir，看两个是否相同。
- **改法**（复现成立时）：
  1. `build_model_apps.py` 在构建前拒绝含点文件、`*.cyobj`、`dirobj.meta` 和符号链接的权重目录；
  2. websdk 的 model 类型按 NdnDirServer 的规则遍历（改 websdk，要和 owner 确认）。
- 这一项和 O6 一起做。

### O5 中｜订阅条目进 `apps/` 时没有防护（已核对）

- **位置**：
  - `src/frame/local_models/model_apps/build_model_apps.py:124-126`：`--only` 写了不存在的名字时什么也不做，返回 0。
  - `:143`：`--prefix` 原样传给 `pikg init --source`，写进 `source_url`。
  - `frame/local_models/src/feed.rs:46-99`：不检查 `source_url`；`frame/control_panel/src/model_apps.rs:483-491` 也接受 http。
- **场景**：
  - 本机试用时 `--prefix http://127.0.0.1:… --install`，接着 `config-feed lock`，就把 localhost 的地址发了出去。
  - `models.json` 里还有没上传的 27B、35B，不带 `--only` 跑一遍就会装进 `apps/`。
- **改法**：
  1. `--install` 要求 `--prefix` 是 `https://aimeta.buckyos.org/ndn`（或者加 `--allow-prefix` 明确放行）；
  2. `--only` 有不认识的名字就报错退出；
  3. `feed.rs` 的单测检查仓库 `apps/` 里每个条目的 `source_url` 都以 `https://aimeta.buckyos.org/ndn` 开头。这只管官方发布的卫生，运行时不检查地址（D4：内容由 `cydir` 核对，信谁由信用表决定）；
  4. 加一个测试：`apps/` 里的条目和 `models.json` 里标了“已发布”的项一一对应（`models.json` 加 `published: true`）。

### O6 中｜发布权重以后没有自动核对，只靠手工 curl（已核对）

- **位置**：设计文档 §5.1.1 第 4 段。rsync、`mv`、curl 都是手工做的，curl 只核对了 PackageMeta。
- **改法**：`build_model_apps.py` 加一个子命令 `verify --prefix <下载服务>`：对 `apps/` 里的每个条目，取 PackageMeta、核对 id，再用 `CyfsNdnClient` 的同一套逻辑把 cydir 的闭包拉一遍（或只取目录对象，核对文件名、大小、chunk 的 id），全部对上才算通过。可以用现成的 `buckyos` 命令行时用它，否则写一个最小的 Rust 示例。手册的第 4 段改成跑这个子命令。

### O7 低｜发布流水线（待核对）

- **位置**：`.github/workflows/ext-model-loader.yml`：先传 R2（`:240`），后建 Release（`:254`）；判断“版本没变”只查 GitHub（`:218-224`）；`ryand56/r2-upload-action@latest` 没有钉版本，却拿着 R2 的密钥（`:241`，`build-all.yml:334` 同样）；`.pikg` 用 `npx buckyos@latest` 打包，不可复现（`:181-184`）。
- **改法**：
  1. 先查 R2 上有没有这个版本，有就失败；
  2. 查清 `gh release create` 回 403 的原因（第二期 §10.7：作业声明了 `contents: write`，推的是 tag），写进本文；
  3. 第三方 action 钉到具体的提交。注意 AGENTS.md 只要求 GitHub 上的 Git 依赖写分支，第三方 action 钉提交要先问 owner；
  4. 打包用 websdk 钉住的版本。

### O8 低｜libgomp 的对应源码在钉版本时没有核对（待核对）

- **位置**：`.github/scripts/ext_tools.py:26` 的 `WITH_SOURCES = {"ext-core"}`，没有 ext-model-loader；`ext-manifest.json:113` 的许可说明里没有提 libgomp。
- **改法**：把 ext-model-loader 加进 `WITH_SOURCES`（发布清单的 `sources` 形式和 ext-core 不一样，要按 ext-model-loader 实际发布的清单核对）；补上许可说明。

### O9 低｜在线项的 id 是全局的（待核对）

- **位置**：`kernel/buckyos-api/src/ext_tools_install/online.rs:205-216`：同一个 id，id 排序最前的包说了算；`kernel/node_daemon/src/model_runtime/detect.rs:446-482` 不检查这个在线项是不是 ext-model-loader 的。
- **风险**：一个 id 排在 `ext-model-loader` 前面、也声明了 `llama-cpu` 的包，它的归档会以 root 身份运行。前提是管理员先装了这样的包。
- **改法**：`ensure_items` 只认 `package == "ext-model-loader"` 的在线项；安装器拒绝声明“别的包已经声明过的在线项 id”的包。

### O10 低｜文档和代码对不上（已核对）

改设计文档：

- §5.1.1 说 aimeta 上和订阅里只有 4B，实际锁了 6 个模型；
- §5.1 说订阅由官方在线签发，实际还没签发、只靠预装；
- §11 的“升级引擎”一段（见 O1、O12）：改成“发 ext-model-loader 的新版本，再在 `local-models` 订阅里发布它”；
- §6 的“最多约 10 秒”：实测加上 1 秒的快照、每秒一次的轮询、探活，约 15 秒再加引擎加载；而且 node_daemon 的一轮里，模型和别的 App 是 `join!` 并行等待的，别的 App 拉镜像会拖慢模型启动。

### O11 中｜添加发布者默认信任所有领域（已核对，D4 的后续）

- **位置**：
  - 设置页添加发布者的对话框，新行的领域默认是 `*`（`frame/desktop/src/app/settings/components/config-feed/PublisherDialog.tsx:30`）；可选的领域只有 `*`、`aicc`、`pikg`（`model.ts:13`），没有 `local-models`。
  - `config-feed keygen` 打印的条目同样是 `{"*": <trust>}`（`kernel/config_feed/src/main.rs:179`）。
- **场景**：管理员为了 AICC 的配置加了一个发布者，按默认保存，这个发布者同时得到了 `local-models` 和 `pikg` 的信用：能替换本地模型的权重，签的软件包也算可信。
- **改法**：
  1. 对话框的新行不预填领域，必须选一个；选 `*` 时提示它包括 `local-models`（给推理引擎提供权重）和 `pikg`（软件包签名可信）；
  2. `KNOWN_DOMAINS` 加 `local-models`；
  3. `keygen` 加 `--domain`，默认是 `aicc`，不再给 `*`；
  4. 在 `design/arch/config_feed.md` §2 和设计文档 §5.1 写明信任 `local-models` 意味着什么（D4 的代价）。
- **验收**：Desktop 的 e2e：新加的发布者不选领域就不能保存；config_feed 测试：`keygen` 默认的条目只有 `aicc`。

### O12 高｜ext-model-loader 的新版本经 `local-models` 订阅到达 Zone（D3 已定）

- **现状**：已装好的 Zone 只有一条路拿到 ext-model-loader 的新版本，就是管理员手工导入。种子只装没有安装记录的包（`kernel/buckyos-api/src/ext_tools_install.rs:993`），所以新版本要等一次系统发布。
- **做法**：复用三样现成的东西，不新造通道：
  - `local-models` 订阅：Control Panel 已经开着它，见 `frame/control_panel/src/model_apps.rs` 的 `start_model_app_feed`；
  - 扩展包的导入：`ext_tools.import`，`frame/control_panel/src/ext_tools_mgr.rs`；
  - 期望状态：`ext_tools.set_desired`，类型是 `kernel/buckyos-api/src/ext_tools.rs:477` 的 `ExtToolsDesired`。

  具体步骤：
  1. **发布端**：`src/frame/local_models/model_apps/feed.layout.json` 加一种 `engine_package`，一个文件一项，id 是包的 manifest id `ext-model-loader`。内容：
     - `app_id`、`version`；
     - `.pikg` 的下载地址：`ext-model-loader.yml` 传到 R2 的那个；
     - `pikg_digest`：`sha256:<hex>`；
     - `platforms`。

     `ext-model-loader.yml` 发完一个版本后生成或更新这个文件，提交进仓库，再按 `design/arch/config_feed.md` §8.6 的流程 `lock`、`build`、`sign`、上传。`frame/local_models/src/feed.rs` 的使用者要认这一种（`supports`、`validate_item`），模型 App 的列表只取 `model_app`。
  2. **预装**：这一项随 `feed.lock.json` 编进二进制，它的版本就是这次系统发布钉的种子版本，所以新 Zone 不会再下一遍。加一个测试：仓库里这一项的版本、digest 和 `publish/exttool/ext-model-loader/ext-manifest.json` 一致，CI 钉的版本也和它一致（`.github/scripts/ext_tools.py`）。
  3. **使用端**（Control Panel）：每次订阅更新后取这一项，和 Zone 的期望状态比较：
     - 期望状态里没有 ext-model-loader，或者版本比它旧，而且这一项不是上次已经处理过的那一版：下载 `.pikg`，核对 `pikg_digest`，检查扩展包清单（和手工导入相同），进 Repo，再写期望状态。`previous` 记旧版本；`record` 的批准人写成订阅：发布者 DID 和快照的 `iat`。
     - 由谁担保：发布的 `.pikg` 目前没有签名（`ext-model-loader.yml` 没有签名这一步），由订阅项担保。订阅项经信用表验过签名，又钉住了 `pikg_digest`，和模型 App 用 `cydir` 钉住权重是同一个道理。包本身有签名时照常按 `pikg` 领域核对（`trust_of`），不可信就不装。
     - 范围只限这一个包：订阅项的 id 必须是 `ext-model-loader`；`app_id` 必须和期望状态里已有的相同，没有记录时必须是官方包的 AppId（`ext_tools_seed_app_id("ext-model-loader")`，`kernel/buckyos-api/src/ext_tools_install.rs:209`）。别的包、别的发布者的同名包，都不经这条路（PIKG 规则 4）。
     - 期望状态里的版本更新（管理员手工装了更新的）：不动。
     - 管理员退回上一版本以后，同一项不再升级，等订阅发出更新的版本。为此要记下“上次处理过的订阅版本”。
     - 下载失败或签名不可信：不改期望状态，在扩展工具页和 `local-models` 的状态里给出原因，下次订阅更新或“立即检查”时重试。
  4. **节点**：node_daemon 照常收敛。正在跑的模型实例继续用旧引擎，停下后按 O1(c) 重新部署；版本和引擎表对不上时由 O1(a) 报 `engine_outdated`。
  5. **界面**：设置页的扩展工具里，这个包标明来源是“订阅（local-models）”，并显示订阅里的最新版本。
- **验收**：
  - control_panel 单测：
    - 订阅给出更新的版本，写入期望状态；
    - 已经是这个版本或更新的版本，不动；
    - 管理员退回以后，同一项不再升级；
    - digest 不符、包的签名不可信、id 或 `app_id` 不对，都不写期望状态，并记下原因；
  - 发布端测试：见第 2 步；
  - DV：按 `design/arch/config_feed.md` §9 起一个本机测试源，发一个 1.0.1，“立即检查”后节点装上新版本；模型实例停下再起，用的是新引擎。
- **依赖**：O1(a)(c)（版本保护和重新部署）先做。

## 5. 测试缺口（和上面的项对应）

- local-models 的测试用的是自己写的简化调度器（`frame/local_models/src/tests.rs:176-240`），停止是瞬间完成的。真实的 `schedule_models`、node_daemon 的延迟、读到的数据落后一轮，都没有覆盖。
  - **建议**：加一个集成测试，用 buckyos-api 里的 `choose_node`、`plan_activations` 和调度器的模型那一段（或者把它拆成可以单独调用的函数），配上一个延迟一轮的节点，跑 K1、K3、K6 的场景。可以单独成一项，放在 K 组的最后。
- 调度器的 `testdata/no_model_rounds.golden.json` 只覆盖没有模型 App 的 Zone。加一份有一个模型 App 的 golden，确认通用 App 的写入不受影响；`requested_at` 变化时，通用的 reconcile 和 `gateway_config` 的改写次数要有上限。
- 每项的验收测试见各项。

## 6. 建议的顺序和分组

按文件分组，同一组交给一个执行者，组之间不碰同一批文件：

| 组 | 项 | 主要文件 | 前置 |
| --- | --- | --- | --- |
| A：共享类型 | K3 的报告字段、K4 的 `measured_at`、U1 的 `LmModelEntry` 字段、O1(a)(b) 的引擎表字段 | `kernel/buckyos-api/src/local_models.rs` | 无；先做，B、C、E 都依赖它 |
| B：local-models | K1、K3、K4、K6、K10、K11、U1（服务端）、U8、U9(a) | `frame/local_models/src/` | A |
| C：node_daemon | K3、K4、K7、U2、U3（节点侧）、O1(b)(c)、O9 | `kernel/node_daemon/src/model_runtime/` | A |
| D：调度器 | K2（调度器侧）、K5、K8、K9、K12 | `kernel/scheduler/src/` | 无 |
| E：Control Panel 和 Desktop | U1（界面）、U3（Desktop）、U4、U5、U6、U9(b)、U11、O11、O12 的第 3、5 步 | `frame/control_panel/src/`、`frame/desktop/src/`；O11 还有 `kernel/config_feed/src/main.rs` | A；U1 的界面等 B；O12 等 C 的 O1(c) |
| F：脚本和 CI | O2、O3、O4、O5、O6、O7、O8、O12 的第 1、2 步 | `.github/`、`src/frame/local_models/model_apps/`、`publish/exttool/ext-model-loader/` | 无 |
| G：AICC | U10 | `frame/aicc/src/` | 无 |
| 最后 | O10、U7、§5 的集成测试和有模型 App 的 golden | `design/aicc/local_models.md` 等 | 前面各组 |

优先级：先做 K1、K2、K3 加 U1、U9(a)、O1(a)(b)，这几项直接决定本地模型在常见场景下能不能用；然后是 U2、U3、K4、K5、O2、O3、U4、O12；其余的放后面。

## 7. 实施记录

（每完成一项记一行：日期、项、提交号、改了什么、跑了什么、还没验证什么。）
