# 本地模型 Review 修复 TODO

日期：2026-12-04。代码基线 buckyos `53171995d`，websdk `80e7333`，cyfs-ndn `9b64939`。状态：12-04 两轮全部实施、提交并推送；ext-model-loader 1.0.0 已发布，线上 `local-models` 已签发（2027-01-04 到期），本机 Zone 已清理并做了 DV（§7 末尾）；§7.1 第二轮的 1、2、7 条已答并实施（未提交），其余待裁决。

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
- **现状（12-04，调度器侧停下了）**：`local-models` 在多 OOD 的 Zone 里**会**有两个实例。
  - `add_local_models` 要一个实例，`SelectorType::Single` 不影响放置。调度器只从实例的上报（`services/<id>/instances/<node>`）数一个内核服务已有几个实例，从不回读自己写进节点配置的 `kernel.<id>` 条目，那些条目也只在 spec 删除时才去掉。
  - 所以第一次放置之后、`local-models` 第一次上报之前，只要任何 spec 变了，调度器就按打分再放一次，可能放到别的节点（放置可以选 Server，现有 golden 里 control-panel 就在 Server 上）。复现：两个 OOD，第一轮放到 ood2；互换两台的内存占用、在上报之前装一个 App，第二轮后 ood1 和 ood2 上都有 `kernel/local-models`。另外，过时的上报一直算数，那个节点没了也不会补放。
  - 这是所有单实例内核服务的通用问题，不只是本地模型。可选：(a) 把节点配置里的 `kernel.<id>` 条目算作已有实例（修所有单实例内核服务，之后过滤条件就是“有 `kernel.local-models` 条目的节点”）；(b) 用 `node_affinity` 把 `local-models` 钉到一个节点；(c) 取上报最新的那个节点。**待 owner 选**，建议 (a)。
  - local-models 侧已做（只看、只管自己所在的节点）。调度器侧没做之前，模型仍可能被绑到别的节点；那时部署因为没有权重而失败，K3 让请求立即失败并带原因，不再等 600 秒。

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
  - **复现了（12-04）**：`#[ignore]` 的测试 `a_gpu_model_read_a_little_over_the_gpu_stays_on_the_gpu`：11776 MiB 的 GPU，读数主机 800 + 显存 11100（合计 11900），重新绑定成 `partial`，预留 gpu0 11776 + mem 124。
  - **方案（待 owner 认可再做）**：
    - 报告：加 `ModelNodeReport.measured_gpu_mb: Option<u64>`，是 `measured_mb` 里显存的部分；CPU 构建、Apple 统一内存、读不到时为 None。node_daemon 的 `measure_process_mb` 分开返回两部分；5% / 64 MiB 的换值门槛仍按合计。
    - spec：`need_mb` 意义不变（合计）。加 `need_host_mb`（默认 0）：模型完全在 GPU 上跑时留在系统内存里的部分。local-models 只从 `gpu` 档的运行写它，等于 `measured_mb − measured_gpu_mb`，调高、调低的规则和 K4 一样。
    - 记账：`need_mb − need_host_mb` 放得进 GPU、`need_host_mb` 放得进内存时是 `gpu` 档，GPU 记 `need_mb − need_host_mb`、内存记 `need_host_mb`（顺带修掉后果一：GPU 模型的主机内存计入 mem 池）。`partial`、`cpu` 不变。
    - 分配：`ModelInstanceAlloc` 加 `need_host_mb`，它变了 `alloc_still_valid` 就重新绑定；`held_reservations` 两部分分别涨。
    - 要改的调用方：`place_on_node`、`choose_node`、`alloc_still_valid`、`from_placement`、安装时的 `FitClass`（传 0）、调度器的 `ModelDemand`/`model_replica`、local-models 的 `estimate` 和 `apply_measured`、node_daemon 的 `detect.rs`。
    - 例子的结果：gpu0 11100 + mem 800，旁边还放得下一个 500 MiB 的模型。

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
- **复现结果（12-04）**：两种都复现了。“卡在 Committed”已修（见 §7）。“升级整写 spec 覆盖中间的写”没修：注册表键上的 CAS 也是取消一次正在进行的提交的手段，不能换键。影响有限：升级保留原来的 `model` 段，下一次 scan 会重新填内容来的字段；丢的是窗口里 local-models 的一次写（例如 `need_mb` 的更新或一次 `running` 申请），后者让那个请求等到超时。可行的修法：对已存在的模型 App spec，除 `model` 段外按 JSON 路径逐字段写。**待 owner 定是否修。**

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

提交号未填的都还没提交（12-04 一次实施，A 组由协调者做，B–G 七组并行）。

- 12-04 A（共享类型）：`kernel/buckyos-api/src/local_models.rs` 加 `ModelNodeReport.failure/deploying/measured_at`、`ModelFailure`、`ModelDeployProgress`、`ModelRuntimeSettings.detect_engine`、`EngineBuild.min_package`（`EXT_MODEL_LOADER_MIN_VERSION = "1.0.0"`）、`BackendStatus.unavailable/requires`、`LmUnavailable::{EngineOutdated, NotInPackage}`、`LmModelEntry.deploy`、`model_node_usable`、`EnginePackageFeedItem`；`engine_backend` 跳过 `unavailable` 的后端，`deploy_options` 把包的问题报成选项的 `unavailable`/`requires`。测试：`cargo test -p buckyos-api local_models`。
- 12-04 U10：通用规则，不为 `local` 特判。`Retry-After` 大于 `MAX_SAME_MODEL_RETRY_DELAY`（2 秒）或 `provider_code` 是 `insufficient_memory`、`model_load_timeout` 时不在同一个模型上重试；仍算“Provider 不可用”，用途的“不可用时”策略照样能换一次模型，没有策略就直接返回错误。改了 `frame/aicc/src/error/mod.rs`（常量移到这里）、`execution/mod.rs`；三个先失败后通过的测试（错误分类、执行循环调用次数、真实 503 + `retry-after: 60` 经 `local` 用的编解码）。设计文档：`aicc_router.md` §9.2、本地模型 §10、验收用例 `l1_routing_fallback_retry_first`。`cargo test -p aicc`：1011 过，快照一个没变。云端 Provider 也受影响：429/503 带超过 2 秒的 `Retry-After` 以前 2 秒后重试一次，现在立即失败或换模型。`retriable` 标志没改（`insufficient_memory` 仍是 `retriable: true`）。未验证：真实 Zone。
- 12-04 O2：`ext_tools.py resolve` 把已发布的 `ext-manifest.json` 整份和仓库里的比较（ext-core、ext-fonts、ext-model-loader 三个包），不同就失败，要求升版本（比 TODO 只比 url、sha256 更严）。测试 `TreeTest`（3 个）。
- 12-04 O3：`test_ext_model_loader.py` 从 `ENGINES` 读 `test_only: false` 的构建，另核对清单版本不低于每个构建的 `min_package`；工作流的 PR 路径加了引擎表和 `node_daemon/src/model_runtime/**`。
- 12-04 O4：**复现了**。同一个权重目录加一个 `.DS_Store`：websdk `pikg build` 钉的 cydir `7040ac98…`（4108 字节），`ndn-dir-serve` 发的是 `76b91774…`（4096 字节）；PackageMeta 回 200、钉住的 cydir 回 404，原来的 curl 核对发现不了。差别：websdk（`cli/modules/pikg_archive.ts` 的 `collectTarSources`）把点开头的文件、`*.cyobj`、`dirobj.meta`、`object.template` 都算进闭包，跟随根内的文件和目录链接，特殊文件报错；cyfs-ndn（`cyfs_ndn_dir_server.rs` 的 `closure_entries`）跳过这些名字，只跟随文件链接，特殊文件静默跳过。第 1 点已做：`build_model_apps.py` 拒绝含这些条目的权重目录（有测试）。第 2 点（websdk 是否对齐下载服务的规则）待 owner。
- 12-04 O5：`models.json` 给六个已发布的模型标 `"published": true`（27B、35B-A3B 不标），测试核对 `apps/` 正好是它们；每个 `source_url` 必须是 `https://aimeta.buckyos.org/ndn/<pkg id>`；`--install` 只接受官方前缀，`--only` 名字不存在就报错。
- 12-04 O6：`build_model_apps.py verify --prefix … [--items] [--only]`（纯 Python，没有现成的 `buckyos` 命令能核对 cydir 闭包）：取 PackageMeta 和条目逐字节比较，遍历 cydir 重算每个 DirObject、FileObject、chunk list 的 id（顺带核对名字和大小），HEAD 每个 chunk 核对存在和大小，不下载内容。对 aimeta 实跑 6/6 ok（约 38 秒）；对 O4 的两个服务，带 `.DS_Store` 的失败、干净的通过。设计文档 §5.1.1 第 4 步改用它。
- 12-04 O7：第 1 点：发布前 `ext_tools.py unpublished` 核对 R2 上没有这个版本（只有 404 算没发布），测试 `UnpublishedTest`（3 个）。第 2 点原因：ext-llm v1.1.0（run 47281130239）和 v1.1.1（47304046274）都是推 tag 触发，tag 是附注 tag，指向一个改了 `.github/workflows/`、不在任何分支上的提交；`gh release create --target "$GITHUB_SHA"` 这时要 workflows 权限，GITHUB_TOKEN 没有，于是 403（GitHub 2023-11-02 的变更）；在 main 上手动触发的成功是因为 SHA 就是 main 的头。读得到的仓库设置都不是原因（没有 ruleset、不可变 release 关、默认 token 可写）。改法：推 tag 时用 `--verify-tag`，不再传 `--target`；未实跑。`ext-core.yml`、`ext-fonts.yml` 有同样的风险，没改。第 4 点：工作流钉 `BUCKYOS_CLI: buckyos@0.7.220`（当时的 npm latest，以后要手工升），并从提交时间设 `SOURCE_DATE_EPOCH`；本机同一个 epoch 打两次包 sha256 相同（`086f5a06…`），不设时不同。第 3 点（第三方 action 钉提交）待 owner，清单见 §7 末尾。
- 12-04 O8：`ext-manifest.json` 的许可写明 libgomp、GCC Runtime Library Exception、`LICENSES/libgomp` 和对应源码（1.0.0 未发布，可以改）；`resolve` 要求 ext-model-loader 有包级 `sources`（每项有 `for`、`/source/` 下的路径，HEAD 核对大小）。测试 `SourcesTest`（2 个）加一个许可断言。
- 12-04 O12 第 1、2 步：`feed.layout.json` 加 `engine_package`；`build.rs` 把每一种的文件都编进去（`PREINSTALLED_FEED_FILES`）；`feed.rs` 的使用者认这一种并按要求校验（schema、id、官方 `app_id`、`sha256:` digest、https、平台非空），`model_apps_from_merged` 仍只取 `model_app`；新增 `engine_package_from_merged`；`build.py feed-item --version <v>` 从 R2 上的发布清单生成条目，工作流发布后生成、经 `resolve --engine-package` 核对、作为产物 `ext-model-loader-feed-item` 上传，并在 step summary 写明提交和 `config-feed lock` 的步骤。第 2 步：Rust 测试 `the_preinstalled_engine_package_is_the_seeded_version` 核对条目和 `ext-manifest.json` 一致，`resolve` 核对仓库里的条目和 R2 上的发布一致（`EnginePackageTest`）。**仓库里还没有这一项**：ext-model-loader 1.0.0 还没发到 R2（404）。用真实的 ext-llm 1.1.1 发布（改名后）跑过生成器，在临时副本上跑过 lock 和 build。
  - O2–O8、O12 的测试：`python3 -m unittest discover -s .github/scripts -p 'test_ext_tools.py'` 24 过（旧脚本 1 失败 24 错）；`ext_tools.py check-table` 通过；`publish/exttool/ext-model-loader` 13 过；`src/frame/local_models/model_apps` 7 过（旧脚本 17 错）；`src/tools/tests/test_prepare_ext_tools.py` 7 过；`config-feed lock` 无变化；`cargo test -p local_models feed` 9 过。未验证：`--verify-tag` 的真实 tag 推送、工作流新增的步骤在 GitHub 上的运行。
  - 影响：build-all 的 `resolve` 现在还会因为发布清单和仓库不同、缺 `sources`、仓库条目和发布不符而失败（现在已经因为 1.0.0 不在 R2 而失败，不会新坏）；第一次发布后要先提交条目和 lock，build-all 才能过。
- 12-04 K1：手工加载（`rt.manual`）、`keep_loaded`（含 local-models 重启后）、有请求在等的模型都算“在等”，空闲的按需模型给它们让出内存；只有按需模型会让，`keep_loaded` 之间不会互相挤。`estimate` 把同一节点上 `requested_at` 更早、还没激活的申请算成阻塞者，等待信息和错误消息写出它们。测试三个（`keep_loaded` 加重启、`model.load`、排在别人后面），后两个也在“落后一轮”的假调度器上跑。
- 12-04 K2（local-models 侧）：服务的节点取运行时的 `device_config.name`（`ServiceConfig.node_id`，没有就不启动）。估算、`catalog.list` 的适配、`deploy.options` 只看这个节点，节点设置只给它建；`hardware.get` 仍列出所有 OOD/Server 节点，别的节点只读；`engine.select`、`device.set` 拒绝别的节点。调度器侧未做，见 K2 下的现状。
- 12-04 K3：node_daemon：部署失败时报 `Failed` + `failure: Deploy` 和原因；`start()` 遇到没部署好就调部署，部署在跑时仍报 `Deploying`、不带 failure，否则以部署的原因失败；退避期间每次被拒也照样报。local-models：`failure == Deploy` 不比较时间，请求在一个 tick 内拿到 `engine_failed`，带节点的原因。报告发布会跳过没变化的写，所以部署失败的 `updated_at` 是第一次报的时间。
- 12-04 K4：node_daemon 就绪时和读数调高 `measured_mb` 时写 `measured_at`，读数没变最多 60 秒（`MEASURED_REFRESH_SECS`）刷新一次，启动时置 0。local-models 只有 `measured_at` 晚于最后一次使用时才按更小的读数调低 `need_mb`。
- 12-04 K5 第一条：调度器给运行中的实例记 `max(alloc, 当前 need_mb)`（`ModelInstanceAlloc::held_reservations`，buckyos-api 新增），涨出来的部分记在最后一个池（`gpu` 档是 GPU，`partial`、`cpu` 是内存）。测试 `a_running_instance_that_grew_is_booked_at_its_need`（4→7 GB，B 不激活；另一个 `partial` 例），修复前失败。第二条：复现了，方案见 K5 下，待 owner。
- 12-04 K6：node_daemon：就绪后崩溃报 `Failed` + `Exited`，就绪前退出或 `fail_start` 报 `Start`；退避后重启报 `Starting`/`Ready`、不带 failure、`last_start_at` 更新（测试核对）。local-models：`Exited` 不算启动失败，spec 保持 running，加载超时从节点新的 `last_start_at` 算；转发时连接被拒的请求在原来的截止时间内重新等待，用原来的请求体再转发一次。
- 12-04 K7：复现了。node_daemon 的 `LocalModel` 记下 `start_failed_at`；`start_failed` 期间 `start()` 读 `users/<owner>/apps/<AppId>/spec` 的 `model.requested_at`，比失败时间新就清掉 `start_failed` 再启动（节点配置里的副本 `requested_at` 是 0，所以读用户的 spec）。不需要改 local-models。测试 `a_new_request_starts_an_instance_whose_start_failed`。限制：只有 OOD（RBAC `ood` 组可读全部配置）读得到用户的 spec；`node` 组的 Server 节点读不到，`start()` 照旧等目标离开 Started。`local-models` 跑在 Server 上时（K2 下的现状）这一项不生效。
- 12-04 K8：确认主循环和安装执行器在一个进程里（`service_main` 起 `schedule_loop(false,false)` 和 `SchedulerServer`，`publish_committed_install` 调 `schedule_loop(false,true)`）。两处和 `refresh_rbac`（同样是读、算、整写，没有 CAS）共用 `system_config_agent.rs` 的 `static SCHEDULE_ROUND: tokio::sync::Mutex<()>`：主循环在 5 秒的 sleep 之后、每轮开始时拿，`refresh_rbac` 整个过程拿。`--boot` 是单独的一次性进程。协调者核对过不会死锁：`refresh_rbac` 只从 RPC 处理里调，`publish_committed_install` 只从 RPC 和启动时的恢复里调，都不在一轮里面。没有测试：`schedule_loop` 要全局运行时和真实的 system-config。
- 12-04 K9：复现了。修了“安装卡在 Committed”：完成安装时，在读和 CAS 写之间有一次 spec 写，以前报 revision mismatch，执行一直停在 Committed 直到调度器重启，激活失败的那条路也一样；现在只要 spec 还是这次部署就重读重试（`MAX_CAS_RETRIES`）。测试两个，修复前失败。`reinstall_between_completion_read_and_write_fails_cas` 的预期改了：这个窗口里来了一次重装，执行立即以 superseded 失败（不可重试），和调度器重启后的恢复一致。没修：升级读 spec 后整写（CAS 只在注册表的键上），中间 local-models 的写会丢；`#[ignore]` 的测试 `an_upgrade_keeps_a_model_section_written_while_it_runs` 留着。后果见 K9 下。
- 12-04 K10：读代码确认了。退避结束时，对失败过、已停下的 `keep_loaded` 模型重新申请；`model.unload` 同时清掉退避，管理员卸下的不会在退避结束时被拉起来。测试两个。
- 12-04 K11：`buckyos_api::model_node_usable(settings, device_state)` 两边共用。local-models 经新的 `ControlPlane::device_state` 读 `devices/<node>/info` 的 `state`；节点被关掉或不是 Ready 时请求立即得到 503 `insufficient_memory`，消息写明原因（AICC 按 U10 不会在同一个模型上重试）。调度器原来的判断就等价（设置 enabled 加 Ready），这里只是改成调用同一个函数，测试 `a_node_whose_device_is_not_ready_takes_no_model_app` 前后都过。
- 12-04 K12：第 2 点不用做：`src/`、`test/`、`publish/`、`design/`、`sdk/`、`doc/` 和 websdk 里没有 App 声明 10000–65535 中 `≡ 8 (mod 16)` 的端口（只有 node_daemon 测试用引擎端口 10024 本身和设计文档的例子 `127.0.0.1:11080`）。第 1 点：节点报告这个 App 的引擎是 `Starting` 或 `Ready`（哪一次运行都行）时才探活；没有报告、`Stopped`、`Deploying`、`Failed` 都不探。别的 App 占着端口时引擎起不来，节点报 `Failed`，所以不会把别人的 `/health` 当成就绪。没按 TODO 写的比较 `last_start_at`：模型被释放后、调度器或节点还没执行停止就又被申请，引擎还是原来那次运行，`last_start_at` 早于新的 `requested_at`，比较时间会让它永远不探活、等满加载超时（协调者审查时发现，测试 `a_model_requested_again_before_its_stop_was_applied_is_ready_at_once` 在比较时间的版本上超时）。另一个测试 `an_engine_is_probed_only_while_the_node_reports_it_running`。
- 12-04 U1：node_daemon 下载引擎构建时，报告带 `deploying: {build, size_bytes, downloaded_bytes}`（总量是第一次看时还没 Ready 的在线项），第一次看到下载就发，之后变了才发、最多 5 秒一次，部署结束清掉。local-models 的 `model.list` 从报告填 `deploy`（Deploying 带进度、Failed 带部署失败的原因），模型停着时也填。界面见 E2。
- 12-04 U2：下载失败（或请求没有回应）让部署失败，自动模式也不再退到下一个构建；驱动、系统版本不够、包的问题、探测失败仍往下退。`is_current` 还核对 `build_versions`，自动模式下链上更前面的构建后来探测可用了，实例在停下时重新部署。`selected` 报已部署的模型实际用的后端（多个时取链上最靠后的）。`detect_seq` 加一会结束部署的退避并立即重新请求失败的在线项，所以 U1 的“重试”立即生效。测试：CUDA 下载失败一次、重试后部署在 cuda13，CPU 从没被请求；停着的实例在更好的构建可用后换过去。
- 12-04 U3（节点侧）：目标是停止、后台部署在跑时，观察到的是 `Stopped`，报告仍是 `Deploying`；带 `removal` 的条目取消部署任务（`DeployTask::Running` 带 `AbortHandle`，`forget` 也取消），报告置为 Stopped。两个旧测试把“停止的目标观察到 Stopped”当成“已部署”，改成等报告说 Deployed。
- 12-04 U6：复现了。local-models：`engine.select` 带 `detect: true` 时写 `detect_engine`。node_daemon：`ensure_engine_build` 带 `download` 参数，`detect_round` 只为 `detect_engine` 下载（`None` 时所有引擎都下），别的引擎只用节点上已 Ready 的构建重新探测。
- 12-04 U7：设计文档 §3、§7 改为“local-models 只给自己所在的节点建设置”。
- 12-04 U8：刷新失败后修一次实例：AICC 里没有就重新 `provider.add`，有就用 `provider.update` 推当前的 key，然后再刷新。测试两个（实例丢了、key 旧了）。
- 12-04 U9(a)：先核对了权限：local-models 在 RBAC 的 `system` 组，AICC 的 `manages()` 对 `CallerPrincipal::System` 放行 `price.update` 和 admin 来源的 `user:` 策略。每次刷新成功后：AICC 对某个模型没有任何价格（`unpriced_models` 里有它或它的变体）时写 `exact:<served_name>@local = {"input_token":0,"output_token":0}`；在 spec 的 `owner_user_id` 的 admin `user:` 策略里让 `local` 可见（`AllModels`），策略已经对 `local` 或 `all_providers` 有设置时不动。写过的记在 `LocalModelsSettings.aicc_grants`（buckyos-api 新增 `LmAiccGrants { prices, visibility }`）；卸载时只删自己写的、仍是 0 的价格项；记过的不再写，管理员删了也不补。测试三个。未验证：真实 AICC 接受这两种写入。
- 12-04 U11：`model.list` 本来就复用 1 秒内的快照，1 秒内第二次调用不碰控制面。10 个用户 × 5 个模型、一个节点时，一次新快照约 166 次 system-config 调用，现在约 116：安装记录按 spec 的 revision 缓存（读 spec 那部分 111 → 61），不再读设备列表。数字是在假控制面上数的、按代码推的，没在真实环境计时。页面隐藏时停止轮询见 E2。
- 12-04 §5 第一条：local-models 的假调度器可以落后一轮（spec 晚一轮读到；引擎启停和节点报告晚一轮生效），只把模型放在 local-models 的节点上，遵守 `model_node_usable`。K1、K3、K6 的测试在落后和不落后时各跑一遍。
- 12-04 §5 第二条：新增 `one_model_rounds.golden.json`（约 350 KB）和测试 `one_model_app_leaves_generic_rounds_alone_and_its_requests_write_little`。第一段：同样十轮、多一个模型 App，所有通用键和没有模型时一样。第二段：内核服务按真实 Zone 那样报告，请求、涨内存、释放、只改 `requested_at` 各两轮：请求、涨、释放各只写一次 ood1 的配置、`gateway_config`、`gateway_info`；稳定的轮次和只改 `requested_at` 的轮次在节点上什么都不写。这个测试先发现了一个通用路径的问题：每次模型请求、释放、`need_mb` 变化都会对所有 spec 重跑通用步骤，重做已删除 App 的移除写入，并重写只有行序不同的 RBAC。改法：`ServiceSpec::generic_part`（模型 App 只有删除算变化），`is_spec_changed` 和 RBAC 的比较都用它，`is_spec_changed` 不再看 model 段和节点的 model runtime（模型那一段每轮都跑）。协调者核对过 RBAC 只按 spec 的类型和 id 生成，不看状态。`no_model_rounds.golden.json` 不变，没重录。
- 12-04 O1 (a)(b)(c)：node_daemon 新的 `package_problem` 检查四种情况：没装 ext-model-loader、版本低于 `min_package`、缺在线项、在线项是别的包声明的。`build_status` 里这个后端 `Unusable`，带 `unavailable`、`requires`，下载字节为 0；部署时自动模式跳过，显式选了这个后端就失败，原因写明需要的版本和装着的版本；驱动、系统版本的原因优先显示。(c) `Deployed` 记 `build_versions` 和 `engine`，版本变了只在实例停下时重新部署（这次改动以前的部署没有 `build_versions`，每个实例下次停下时会重新部署一次）。
- 12-04 O9：复现了。`ensure_items` 只用 `package == ext-model-loader` 的在线项；`ToolsRoot::check_ownership`（`kernel/buckyos-api/src/ext_tools_install.rs`）拒绝声明了别的已装包已声明的在线项 id 的包（安装和 `activate_existing` 都查），所以 control_panel 不用改。测试 `an_item_is_one_package_s_and_leaves_with_it`（改写自 `an_item_leaves_with_the_last_package_that_declares_it`）。**迁移**：还装着旧 `ext-llm` 的节点，在删掉 ext-llm 之前用不了本地模型（同 id 的在线项是 ext-llm 的，节点不用），ext-llm 激活时 ext-model-loader 也装不上。不做兼容代码（AGENTS.md），升级这些 Zone 时手工删 ext-llm。
- 12-04 U3（Control Panel 侧）：卸载等实例停下时，模型 App 正在部署（下载引擎）的实例不算运行中；正在跑的引擎、别的 App 类型正在部署的实例照旧等。节点侧取消部署见上面 U3（节点侧）。测试 `uninstalling_a_deploying_model_instance_does_not_time_out`（修复前失败）。
- 12-04 U4：(1) inspect 一个模型 App 时，上报了硬件的节点上没有引擎能跑这个变体，就以 `no_engine` 阻塞，消息逐个列出“引擎 × 节点”的原因（如 `mlx on ood1: platform darwin-arm64`，也包括 `engine_outdated`）；还没有节点上报、或者原因只有 `not_detected` / `node_disabled` 时不拦。测试 `a_variant_no_device_can_run_blocks_the_installation`。(2) 核对属实，**选了“安装器拒绝”**：Zone 里已经装了同一个目录模型的一个变体时，再装另一个变体以 `model_variant_installed` 阻塞，同一个 App 的升级不受影响。理由：AICC 的 standard-models 只读 `id`、按完全相同或快照后缀匹配，第二个变体的名字 `<目录名>-<变体>` 什么也匹配不上；按目录 id 提供要改 AICC 或者让 id 冲突。以后要放开，删掉这个检查即可。测试 `a_second_variant_of_an_installed_model_is_refused`。
- 12-04 U5（Control Panel 侧）：取消安装（下载中或之后的阶段）删除已下载的权重（文件、store 里的对象、pin），正在进行的下载或已装的模型 App 在用的除外；失败的安装保留权重，重试时复用已下好的块。新增 `apps.install.model_failures`（每个模型 App 最新一个失败、没放弃、没装上的安装任务，带原因和已下载的字节；只读 Agent 也能调）和 `apps.install.abandon {task_id}`（删权重，任务记 `model_install_abandoned`；已取消的任务也接受）。测试 `released_weights_leave_no_files_and_no_pin`、`only_the_newest_failed_task_of_a_model_not_installed_is_listed`。已知竞态：和现有的卸载释放一样，取消可能删掉同一份权重的另一次安装下载完、还没装上时在用的权重。界面见 E2。
- 12-04 O11 第 3、4 点：`config-feed keygen` 加 `--domain`，默认 `aicc`，不再给 `*`（测试 `keygen_trusts_only_aicc_unless_told_otherwise`）。`design/arch/config_feed.md` §2 加一条信任 `local-models`、`*` 意味着什么（D4 的代价），§8.5 的 keygen 一行和 §9 第 1 步写了 `--domain`；设计文档 §5.1 加“信任谁”一段。第 1、2 点见 E2。
- 12-04 O12 第 3 步和第 5 步的数据：新文件 `frame/control_panel/src/ext_tools_feed.rs`，复用手工导入的代码（移成共用的函数）。订阅给出比期望状态（没有记录时比种子）更新的版本、且不是上次处理过的那一版时：下载 `.pikg`，打开时核对 `pikg_digest`，核对是扩展包、清单的 id 和版本、AppId 都和订阅项一致，包未签名或由 `pikg` 领域受信的发布者签名（别的签名者拒绝），走 `import_preview` 的同一套检查，进 Repo，写期望状态。批准人写 `config_feed:local-models/<发布者 DID>`（预装的是 `/preinstalled`），批准时间是快照的 `iat`，来源 `link`、curator `config_feed:local-models`；只有种子时 `previous` 记种子的版本。处理过的版本（版本加 digest）和最后一次失败记在新键 `system/ext_tools/feed/ext-model-loader`，管理员退回以后同一项不再升级；管理员停用了 ext-model-loader 时什么都不做、也不记为已处理。失败不改期望状态，下次订阅更新或“立即检查”（新的 `ext_tools.check_feed`）时重试，没有定时重试。`ext_tools.status` 对 ext-model-loader 多一个 `subscription` 字段（订阅里的最新版本、处理过的版本、最后的失败、当前版本是不是订阅写的）。`preinstalled_entries()` 只取模型 App。测试三个（更新的版本写入、退回后不再升级；Zone 里已是同版本或更新的不动；digest 不符、签名不可信、`app_id` 不对、404 都不写并记下原因，之后重试能过）。没有单测、只在 Zone 里跑的部分：真实下载、签名核对、进 Repo、`check_feed` / `status` 端到端；新键的权限没在真实 Zone 核对；订阅里还没有这一项，`latest` 是 null。
  - E1 的测试：`cargo test -p control_panel` 296 过、1 忽略（有一次整跑 `agent_signing::tests::an_agent_signs_with_its_own_key_and_the_reader_accepts_it` 失败，单跑和下一次整跑都过，不是这次改的文件）；`cargo test -p config_feed` 全过。
- 12-04 K5（入口侧）：local-models 的 `estimate` 也按 `held_reservations(need_mb)` 记运行中的实例（占的内存和等待信息里写的占用者），和调度器一致；排在前面还没启动的申请仍按分配记。测试 `a_running_model_that_grew_holds_its_current_need`（A 从 4 GB 涨到 7 GB、池 10 GB，B 要 4 GB：立即得到 503 `resource_busy`，写明是 A，不发申请）。
- 12-04 O10：设计文档 §5.1 第 4 步改为线上的 `local-models` 还没签发过（12-04 核对 `https://aimeta.buckyos.org/local-models/stable/snapshot.jwt` 是 404，`aicc` 的是 200），现在只靠预装；§5.1.1 改为源站上和预装订阅里是标了 `published` 的六个模型（F 的 `verify` 核对过）；§6 的“最多约 10 秒”改为快照、调度器一轮、node_daemon 一轮加轮询和探活约 15 秒再加引擎加载，并写明 node_daemon 一轮里模型和别的 App 是 `join!` 并行等待的（`node_daemon.rs:1482`）；§11 的“升级引擎”改为五步：改在线项（和 `min_package`）、Mac 上一致性检查、发 ext-model-loader、在 `local-models` 订阅里发布、Zone 自动装上，节点按 `build_versions` 在实例停下后换构建；另写了 `engine_outdated`、`not_in_package` 和“只用 ext-model-loader 的在线项”。
- 12-04 文档：`doc/zh_CN/aios-overview.md` 的本地模型一句改为运行在 `local-models` 所在的节点上；D 改了 `doc/zh_CN/kernel-scheduler.md`、`flow-scheduler-loop.md`。三篇的英文、法文译文现在是 stale（`python3 src/tools/doc_translations.py check`），要按 `harness/SKILLS/doc-translate/SKILL.md` 重新翻译。`buckyos_admin/references/providers.md`：同模型重试的例外（U10）、发布者只给需要的领域（O11）、模型只在 `local-models` 的节点上跑、`no_engine` / `model_variant_installed`、取消删权重 / 重试 / 放弃、部署进度和失败、`insufficient_memory` 的新含义、0 价和可见性（U9）、引擎崩溃后请求等重启；`storage-tools.md`：ext-model-loader 经订阅自动升级、`subscription` 字段、`ext_tools.check_feed`、旧 `ext-llm` 要先停用。
- 12-04 Desktop（E2）：
  - 类型：`datamodel/local-models.ts` 和 mock 跟上 A 组的字段（`deploy`、`unavailable`/`requires`、`engine_outdated`/`not_in_package`、`model_node`）。
  - U1 界面：模型行显示“准备中（下载引擎 x%）”和进度条，或“部署失败：原因”，管理员有“重试”（对那个节点和引擎调 `engine.select`，`detect: true`）；部署选项里把两种包的问题说成人话。新的 mock 场景 `deploy`（Mac 上的旧 ext-model-loader 1.0.0：MLX `not_in_package`、测试引擎要 1.1.0）。
  - 硬件面板：只有 `model_node`（`hardware.get` 新字段，协调者补在 buckyos-api 和 local-models 里）能改，别的节点只读并写明原因。
  - U9(b)：就绪（填好、没被遮蔽）的模型有“选择用途”（所有用户可见），打开路由管理、只列这个模型能服务的用途，打开一个时已选好这个模型，按“保存”才写。没开放 `local_first` / `strict_local` 的编辑（§7.1）。
  - U11（界面）：浏览器标签页隐藏时本来就停了，这一半没复现；AI Center 窗口最小化时仍每 5 秒轮询，复现并修了：页面不在屏幕上时本地模型的所有轮询都停，回来时重新读一次。
  - O11 第 1、2 点：新行不预选领域，没选就不能保存；选 `*` 时提示它也包括 `local-models`（给推理引擎提供权重）和 `pikg`（软件包签名可信），这两个单独列了或 `*` 的信用低于 0 时不提示；`KNOWN_DOMAINS` 加 `local-models`。
  - U3（Desktop）：“删除”之后在设置区跟踪卸载任务（“正在删除…”），失败或取消时在那里显示原因，模型留在列表里。跟踪只在内存里，刷新页面就没了。
  - U5（Desktop）：失败的模型安装留在列表里，带原因和已下载的量，“重试”（要密码，接着下载）和“放弃”（释放已下载的权重，没有确认步骤）；只对管理员读。
  - O12 第 5 步：设置 › 扩展工具里 ext-model-loader 显示“由订阅（local-models）启用”、订阅里的最新版本和发布者、最后一次失败的原因，和“立即检查”按钮（`ext_tools.check_feed`）。
  - 安装对话框：`no_engine` 列出每个引擎、节点和原因，`model_variant_installed` 说成一句话，安装按钮保持禁用。协调者审查时把这两项改成读 `ModelInspectInfo` 的新字段 `no_engine`（不可用的部署选项）、`variant_installed`，不再解析英文消息（control_panel 的 `no_engine` / `other_variant` 返回数据，消息由数据生成）。
  - 新文字在中、英和 8 个语言文件里都有。`settings.config-feed.spec.ts` 的五个测试在改之前就因为手机上设置页没了搜索框、AI Center 导航改成了标签页而失败，只改了选择器。
  - 测试（`src/frame/desktop`）：`pnpm check`、改过的文件的 eslint 干净；datamodel `local-models.test.ts` 17 过，`aicc-usecases`、`my-voice` 13 过；`playwright.aicc.config.ts` 54 过 1 失败（`aicc-usage.spec.ts` 的 “usage detail separates input and output…” 期望 `1.0` 实得 `1.0 (99 EUR)`，用量页这次没动，没在基线上确认）；默认配置下 `settings.config-feed`、`settings.ext-tools`、`app-installer-real`、`pikg-trusted-publishers`、`self-my-voice`、`app-service-runtime`、`agent-browser.online`、`desktop-window-minimize` 68 过。只在 mock 上跑过，没连真实 Zone。安装器 `no_engine` / `model_variant_installed` 的测试和代码一起写的，没先跑失败。
  - 顺带看到、没改：`i18n/pikg-publishers.ts` 的 18 个键（发布者对话框里 `*`、`aicc`、`pikg` 的说明）所有语言文件里都没有，显示英文。
- 12-04 另：node_daemon 的探测结果改按 `"{engine}/{build}"` 存。以前 llama.cpp 和 mlx 都有叫 `darwin-arm64-metal` 的构建，互相覆盖；已有的 `probes.json` 条目会重新探测一次。
  - B、C、D 的测试：`cargo test -p local_models` 56/56（最后一版连跑 3 次）；`cargo test -p buckyos-api local_models` 23 过；`cargo test -p node_daemon model_runtime` 40 过、4 个要真实 llama-server 的忽略（基线 30 过）；`cargo test -p buckyos-api ext_tools` 36 过、2 忽略；`cargo test -p scheduler` 115 过、2 忽略，另 21 过；两份模型 golden 连跑 8 次都过。各组都先在旧代码上跑过新测试，确认失败。未验证：真实 Zone、真实硬件、真实引擎测试。
- 12-04 O7（第二轮）：第三方 action 全部钉到提交（11 个、47 处，行尾注释保留原 ref；`@latest`/`@stable`/`setup-deno@v2` 注明是 12-04 指向的提交），`actions/*`、`github/*` 以外都算第三方（含 `docker/*`）。看过 `r2-upload-action` 33ebb7a（v1.5）：密钥只发往 `<account>.r2.cloudflarestorage.com`，没看到外传（打包的依赖没逐行读）；有两个毛病：分块失败时重试计数写错（会重试到作业超时，只影响 100 MB 以上的文件）、吞掉 HTTP 412（文件被跳过、步骤照样成功；ext-core、ext-model-loader 上传后有 `resolve` 能发现，ext-fonts 没有）。`ext-core.yml`、`ext-fonts.yml`、`agent-daemon.yml` 推 tag 时 `--verify-tag`；ext-core、ext-fonts 钉 `buckyos@0.7.220`、`SOURCE_DATE_EPOCH` 取提交时间、上传前 `ext_tools.py unpublished`。新测试 `.github/scripts/test_workflows.py`（第三方 action 必须钉 40 位 SHA 并带注释；推 tag 会跑的工作流不许无条件 `--target "$GITHUB_SHA"`），接进 `build-all`（Linux/macOS/Windows 构建之前）和 `dev-tests` 的快速单测；`test_ext_tools.py` 加 `PackTest` 和三个包都先查 R2 的检查。`python3 -m unittest discover -s .github/scripts -p 'test_*.py'` 66 过。ext-fonts 同一 epoch 打两次包 sha256 相同。AGENTS.md 加了一行：第三方 action 钉提交，不算“依赖用分支”那条规则。未在 GitHub 上实跑，没有 actionlint。没改的：`ext-core-latest`、`agent-daemon-latest` 这两个滚动 tag 仍用 `git push --force` 移动，推 tag 的提交不在分支上时可能遇到同样的权限限制。
- 12-04 K2（调度器侧，第二轮）：owner 定一个 Zone 一个 `local-models`。`create_scheduler_by_system_config` 把节点配置里的 `kernel.<id>` 条目算作内核服务的实例（所有内核服务，不论节点状态）；上报只给同节点的条目带来存活时间、状态、端口，没有条目的上报不再算。第一次上报前 spec 变了也不再放第二份；节点不再 Ready 或没了，条目也不迁走（`local-models`、`repo-service` 的数据在那个节点上），要换由管理员删条目。模型的候选节点只有 `local-models` 所在的节点（`NodeScheduler::local_models_node`），放不下就不绑定；有两个（以前的调度器留下的）时取节点 id 最小的、每轮告警（不依赖上报和打分，模型不会来回换节点）；别的节点上的模型实例，运行中的停掉，挂起的重新绑到候选节点。测试 `a_kernel_service_is_placed_once_before_it_reports`（第一轮的探针场景）、`model_apps_go_only_on_the_local_models_node`、`with_local_models_on_two_nodes_model_apps_go_on_the_first` 修复前失败；`a_node_whose_device_is_not_ready_takes_no_model_app` 改成单节点（修复前它让整轮失败）；删了 `nodes_are_chosen_by_capacity_and_gpu_fit`（调度器不再在节点间选）。两份 golden 重录，差别逐条核对过：spec 变化的轮次不再重写 node2 的内核服务条目和网关配置（原来是重新放置，正是 K2 的问题），快照保留内核服务实例；`one_model_rounds` 另有新夹具（`local-models` 在 ood1）带来的条目、RBAC 行。设计文档 §6、`doc/zh_CN/kernel-scheduler.md` 已改。
- 12-04 K9（第二轮）：升级覆盖已修。已有 spec 的模型 App 提交时按 JSON 路径逐字段写、不写 `model` 段（`install_plan_executor.rs` 的 `spec_fields_but_model`），CAS 仍在注册表的键上（取消照常）。`an_upgrade_keeps_a_model_section_written_while_it_runs` 去掉 ignore，修复前失败（`need_mb` 6000 而不是 7000）。仍会丢的：升级本身写 `state: stopped`，升级期间（或刚好之前）的一次 `running` 申请会丢。
- 12-04 K5 第二条（第二轮）：报告加 `measured_gpu_mb`（node_daemon 的 `measure_process_mb` 返回合计和显存两部分；CPU 构建和 macOS 为 None；换值门槛仍按合计）；spec 的 `model.need_host_mb`（默认 0，为 0 不写出，所以 golden 不变）。local-models 只在实例运行中、报告 Ready、`gpu` 档时写 `measured_mb − measured_gpu_mb`，调高、调低同 K4；`need_mb` 回到估算（换权重、换引擎、改 `ctx_size`）时置 0。`place_on_node`、`choose_node`、`alloc_still_valid`、`from_placement`、`held_reservations` 加 `need_host_mb`：`gpu` 档 GPU 记 `need_mb − need_host_mb`、内存记 `need_host_mb`，运行中两部分各自涨，`need_host_mb` 变了停着的实例重新绑定；主机部分放不进内存时这个节点不放，不退到 `partial`；安装时的 `fit_class` 按 0。测试：调度器 `a_gpu_model_read_a_little_over_the_gpu_stays_on_the_gpu` 去掉 ignore（gpu0 11100 + mem 800，500 MiB 的模型同时激活，15500 MiB 的 CPU 模型等）；buckyos-api `a_gpu_model_books_its_host_part_in_memory`；local-models 两个、node_daemon 两个（只测纯函数，没有假的 GPU 读数可用来跑整条路径）。用户能看到的：GPU 模型的常驻内存现在占内存池，CPU 模型可能要等；读数略超显卡的 GPU 模型保持 `gpu`，不再占满整块 GPU。已知：在主机部分算出来之前绑定的运行中 `gpu` 实例，会同时按旧的 GPU 预留和新的主机部分记账，停下重绑以前多记一些。偶发失败：`local_models` 的 `load_timeout_fails_the_start_and_backs_off` 整跑时偶尔失败（协调者合跑也遇到一次）：退避期间断言状态是 `Failed`，但快照可复用 1 秒、假调度器还没停掉实例时状态是 `Stopping`（产品上正确的过渡状态）；测试改成允许 `Stopping` 再等到 `Failed`，之后整跑 5 次都过。
- 12-04 O4 第 2 点（第二轮）：websdk `pikg build --content-dir`（`cli/modules/pikg_archive.ts`，只对 `dirClosureInPlace` 生效）和 cyfs-ndn `closure_entries`（新函数 `is_not_content`）用同一份忽略名单，任何深度、只看名字、大小写精确：点开头的、`*.cyobj`、`dirobj.meta`、`object.template`、`__MACOSX`、`Thumbs.db`、`ehthumbs.db`、`desktop.ini`、`$RECYCLE.BIN`、`System Volume Information`。两边会读得不一样的条目（指向目录的链接、悬空链接、指到目录外的链接、特殊文件）由 websdk 以 `INVALID_SOURCE` 拒绝；指向目录内文件的链接两边都当那个文件。别的 `dir` 子包（`createDirSnapshot`）和 tar.gz 不变（有测试钉住）。`build_model_apps.py` 不再拒绝垃圾，布局时只放 cydir 里有的（空目录照放、链接按目标硬链接），只拒绝 websdk 拒绝的。顺带修了 websdk CLI 的路径策略没放行 `--content-dir`（权重目录不在工作目录或 home 下时 build 失败）。悬空链接对所有包类型都改成清楚的 `INVALID_SOURCE`（以前是 `INTERNAL_ERROR`）。端到端：带 `.DS_Store`、`__MACOSX/`、`Thumbs.db`、`desktop.ini`、`.git/` 的目录，websdk 和新的 `ndn-dir-serve`（直接服务、按布局服务）都给出 `cydir:e0525be9…`，和干净目录相同，`verify` 通过；12-03 的旧静态版直接服务时不同，按 `build_model_apps.py` 的布局服务仍通过（布局里没有垃圾）。六个已发布模型用新代码离线重建，条目和 `apps/` 完全一致。测试：websdk `pikg_test.ts` 39、`test:cli` 226 过 3 忽略、`check:cli` 通过；`cargo test -p ndn-toolkit` 108（新增 `junk_left_by_file_managers_is_not_in_the_closure`）；`model_apps` 9。cyfs-ndn 的 `doc/ndn_dir_router 需求.md`、websdk `doc/modules/pikg.md` §10、设计文档 §5.1 已改。未验证：Windows、macOS；特殊文件的拒绝在 websdk 没有单测（Deno 测试权限建不了 FIFO），手工和 Python 测试覆盖。
- 12-04 U9(b) 第二部分（第二轮）：管理员可以在 Zone 默认里按用途改调度 profile（五种，含 `local_first` / `strict_local`，可锁）。AICC：`routing.usecase.set` 在 `target: "zone"` 上接受 `profile`（值或 `{value, locked}`）和 `clear: ["profile"]`，存在 `logical_tree.<path>.policy.profile`，清掉时去掉空节点；`user`、`group:` 目标带 `profile` 报 `invalid_request`；未知用途拒绝；和上层锁冲突报 `policy_denied`；revision 过期报 `settings_revision_conflict`；权限走现有的设置写入，不变。`UsecaseRow` 加 `profile`、`profile_source`（`default` | `zone`）、`profile_locked`（buckyos-api、websdk、Desktop 三处类型）。AICC 测试确认：profile 只影响默认路由的排序；`local_first` 对某层选定的模型不起作用；`strict_local` 也会跳过选定的云端模型（跳过原因 `local_provider_required`，回到只含本地 Provider 的默认路由）；没锁时请求的 `profile` 能覆盖它。CLI：`buckyos ai usecase set … --zone-default --profile <p>` / `--clear profile`（不带 `--zone-default` 报 `INVALID_ARGUMENT`），`buckyos ai routing` 多一列 `profile`。Desktop：Zone 默认视图的用途编辑里有“调度方式”选择（“使用内置设置（X）”、五个值、锁定），别的视图只读，每个值一行说明，并写明只在没有任何层选定模型时起作用、`strict_local` 也跳过选定的云端模型；15 个新键、10 种语言。测试：AICC 新增 5 个（`cargo test -p aicc` 1016 过，路由快照没变）、buckyos-api 2 个（`aicc` 47 + 1 过）、websdk `test:cli` 226 过 3 忽略、jest `aicc_client` 23 过、Desktop `pnpm check`、datamodel 13 过、`playwright.aicc.config.ts` 55 过 1 失败（已知无关的用量页那个）。设计文档 `aicc_router.md` §10.5、§11.1、§12.1、§12.4 和 `providers.md` 已改。取舍：profile 来自 admin 的根或上级目录策略时 `profile_source` 也报 `zone`，这时“使用内置设置”发出的 clear 不改变什么；和上层锁冲突报 `policy_denied`（文档别处写的是 `AICC_ROUTE_POLICY_LOCKED`）。顺带看到没改：`aicc_router.md` §10.5 的表里还是旧的权重（`cost` 等），和 §10.3 矛盾。
- 12-04 合跑（协调者，各组都改完以后）：`cargo test -p buckyos-api local_models` 23 过、`ext_tools` 36 过 2 忽略；`-p node_daemon model_runtime` 40 过 4 忽略；`-p scheduler` 115 过 2 忽略 + 21 过；`-p control_panel` 296 过 1 忽略；`-p config_feed` 全过；`-p aicc` 1011 过；`-p local_models` 56 过；`cargo check --workspace --tests` 通过（新出现的警告都在这次没改的文件里）。Desktop 的 `pnpm check` 和安装器、本地模型的 e2e 见上面 E2 一条。共 96 个文件（4 个新文件），未提交。
- 12-04 第二轮合跑（协调者，五个执行者都完成后）：`cargo check --workspace --tests` 通过（警告都在没改的文件里，如 aicc `settings/mod.rs`）；`cargo test -p buckyos-api` 513 过 3 忽略（另 5 个测试目标全过）；`-p node_daemon model_runtime` 42 过 4 忽略；`-p scheduler` 119 + 21 过、0 忽略；`-p local_models` 58 过（连跑 5 次）；`-p control_panel` 296 过 1 忽略；`-p config_feed` 全过；`-p aicc` 1016 过。Python：`.github/scripts` 66、`model_apps` 9、`ext-model-loader` 13 全过。websdk：`pnpm build` 重建 `dist/`、`cli/dist/`；`check:cli`、`test:cli` 226 过 3 忽略、`test:cli-conformance` 过；`jest` 1708 过 1 失败（`file_meta.test.ts` 读仓库外 `../../media_samples` 的 `dk10000.pdf`，没改过的文件）。Desktop：`pnpm check` 过；`playwright.aicc.config.ts` 55 过 1 失败（已知无关的 `aicc-usage.spec.ts`）；`settings.config-feed`、`settings.ext-tools`、`app-installer-real` 25 过；datamodel 30 过。中文稿 `aios-overview.md`、`kernel-scheduler.md`、`flow-scheduler-loop.md` 改了，英文、法文译文按 `harness/SKILLS/doc-translate` 只改对应段落，`doc_translations.py check` 全部 current。

- 12-04 提交与推送（owner 答复 6“发布一下”）：websdk `0404a42`（pikg 闭包忽略名单）、`a7c3a3a`（AICC profile、重建 `dist/`）；cyfs-ndn `2fd158e`；buckyos `deca0f82f`（CI：钉 action、ext-core/ext-fonts 发布）、`1551d63e6`（本 TODO 的实现）、`e8b989a50`（引擎包条目）。
- 12-04 发布 ext-model-loader 1.0.0：在 `1551d63e6` 上 dispatch `ext-model-loader.yml`（`publish=true`），run 47453274661 四个作业全过（引擎表与下载、打包、node_daemon 用 CPU 构建跑最小模型、发布），release `ext-model-loader-v1.0.0` 带五个平台的 tar.gz、`.pikg`、gcc-10 源码和 `manifest.json`。产物 `ext-model-loader-feed-item` 提交为 `model_apps/engine_packages/ext-model-loader.engine_package.json`，`config-feed lock` 后 `cargo test -p local_models feed` 9 过；`ext_tools.py resolve` 通过（build-all 之前卡在这一步）。R2 上 linux-x86_64 包的 sha256（`caad5527…`）和本机 `prepare_ext_tools.py` 打的种子相同：打包可复现。
- 12-04 aimeta：`ndn-dir-serve` 换成 cyfs-ndn `2fd158e` 的 musl 静态版（旧的备份在 `/root/backups/aimeta-models/ndn-dir-serve.20261203`），重启后 `build_model_apps.py verify` 六个模型全 ok。网关 `/etc/aimeta/gateway*.yaml` 的 `public_feed` 加了两行 `/local-models/stable/snapshot.jwt`、`/local-models/items/*.json` → `call-server feed`（备份在 `/root/backups/aimeta-gateway-config/20261204/`），建了 `/srv/aimeta/feed/local-models/{stable,items}`（`aimeta-cyfs`，0750）；重启后 aicc 快照、`/ndn/` 照常 200。
- 12-04 签发线上 `local-models`：按 config_feed §8.6（`check-lock` → `build` → `sign --namespace local-models` → `verify`），7 项（6 个模型 App + ext-model-loader 引擎包），`iat` 1796430627（2026-12-05T00:30:27Z），`exp` 1799022627（2027-01-04，30 天，到期前要重签）；上传时远端确认原来没有快照再原子 `mv`。公网下载整份发布后 `verify` 通过，快照和 7 个条目与暂存逐字节相同。
- 12-04 本机 DV 环境清理（test.buckyos.io）：部署前 Zone 已坏，verify-hub 从 13:06 起每次都报 `Key not exist: devices/verify-hub/doc`，所有登录被拒；`uv run buckyos-build.py` + 不带参数的 `uv run start.py` 重新部署后恢复。节点因 ext-llm 也声明了 `llama-cpu` 拒绝种子（`seed failed: ext-llm already declares the online item llama-cpu`）；`ext_tools.set_desired {id: "ext-llm", enabled: false}` 后节点移除 ext-llm、从种子装上 ext-model-loader 1.0.0。本机构建产物 `src/rootfs/bin/ext-tools/` 里改名前留下的 ext-llm 1.1.0（清单项和 tar）删了：`prepare_ext_tools.py` 只在 ext-core 变了时重写种子清单，别的开发机要跑一次 `prepare_ext_tools.py --force`。`ext_tools.check_feed`：Zone 收到线上签发（发布者 `did:web:buckyos.org`、`snapshot_iat` 与公网一致），1.0.0 和种子同版本，记为已处理、不重装。
- 12-04 本机真实 Zone DV：`hardware.get` 报 `model_node: ood1`；引擎 `llama-cpu` 来自 ext-model-loader、`probe: usable`。U9：devtest 直接 `chat qwen3.5-4b@local`，冷启动 16.5 s 成功（之前留下的失败记录随这次请求清除）。K12：`unload` 后立刻再请求，18.9 s 成功（不是卡到 600 s 加载超时）。K4：卸载重绑后预留按实测（4337）。U9(b)：`routing.usecase.set {target: "zone", usecase: "embedding.text", profile: "local_first"}` 后这个用途的默认路由从 `gemini-embedding-001@gemini-default` 换成 `qwen3-embedding-0.6b@local`，`profile_source: zone`；`target: "user"` 带 profile 报 `invalid_request`；`clear: ["profile"]` 后恢复原样。embedding、reranker、tts-0.6b 三个模型“立即加载”10–15 s 就绪，再卸载。Desktop `tests/dv/local-models.spec.ts`（只读：列表、硬件、安装器对话框、App 管理、桌面）1 过，安装器显示“Signed by did:web:buckyos.org via the official model feed”。新调度器一轮约 5 s，和之前相同，没有新的告警。DV 结束时：4B 就绪（空闲后自己停），另三个停着，没有 failed。
- 没验证的：K6（引擎以 root 运行，没有 sudo 密码杀不掉）；K3、U1 的部署进度、U3（这台机器没 GPU，`llama-cpu` 已下载，没有要下载的引擎构建；没装新模型）；O12 的自动升级（线上和种子都是 1.0.0，没有更新的版本可升）；U10；Windows、macOS 节点。

- 12-04 第二轮答复后（§7.1 第 1、2、7 条）：
  - 第 7 条“清掉”，按“原因不再成立就清”两处都改：
    - node_daemon：`DeployTask::Failed` 记下失败时本节点 ext-model-loader 的安装记录（版本 + 包摘要，`loader_install`）；装上、升级或移除后，下一轮不再等退避，像 `detect_seq` 变了一样（`mod.rs` 的 `deploy()`）。测试 `an_ext_model_loader_install_ends_the_deploy_backoff`（先失败：退避期间装包后仍返回退避错误）。
    - local-models：失败来自节点报的部署失败时，`ModelRt.deploy_failed_at` 记下那份报告的 `updated_at`；之后节点报告更新且不是 `deploying`、`failed`，就清 `last_error` 和退避，模型回到 `stopped`，请求立即启动（`service.rs` 的 tick）。测试 `a_failed_deploy_is_cleared_once_the_node_deploys_the_model`（先失败：模型一直停在 `failed`）。节点再报一次部署失败时不清。
  - 第 1 条“按建议”：不加放置规则，安装前拒绝。Control Panel 的 `apps.inspect`（`complete_inspection`）在本节点（`device_config.name`）不是 `local-models` 所在节点时加阻断 `local_models_on_another_node`；`local-models` 所在节点按调度器的规则取：节点配置里有 `kernel.local-models` 条目、节点 id 最小的。`local-models` 还没放置、或读不到本节点名时不拦。纯函数 `other_node_issue`，测试 `a_model_is_refused_where_the_weights_and_local_models_are_on_different_nodes`（先编译失败）。Desktop 安装器认这个代码，显示“这个 Zone 暂时不支持本地模型……”（10 种语言，UI 里节点叫“设备”），安装按钮禁用；e2e `app-installer-real.spec.ts` 的阻断用例加了这一段（先失败）。
  - 第 2 条“可以接受”：不改，只记录。
  - 文档：`design/aicc/local_models.md` §4（安装检查的阻断原因）、§6（部署退避）、§7（模型状态）；`providers.md` 的本地模型一段。
  - 测试：`-p node_daemon model_runtime` 43 过 4 忽略；`-p local_models` 59 过；`-p control_panel` 297 过 1 忽略；`cargo check --workspace --tests` 通过；Desktop `pnpm check` 通过，`app-installer-real.spec.ts` 13 过。`desktop-i18n.spec.ts` 8 种语言失败，缺的都是以前的键（`filebrowser.mount.*` 432 条、`appInstaller.trustedBy.*`、`settings.configFeed.*` 等），这次加的键不在其中，没修。
  - 没做真实 Zone DV：本机是单节点 Zone，第 1 条的阻断碰不到；第 7 条要让部署失败再恢复，需要卸掉 ext-model-loader。

### 7.1 待 owner（12-04）

**owner 12-04 的答复**（按下面“要裁决的”编号，对应关系由协调者整理）：
- 1 K2：目前用单实例规避，一个模型在一个 Zone 里只有一个 Provider（`local`）；多实例要按 session 稳定选择（引擎的提示缓存），是 0.8.0 的工作。→ 调度器不再重复放置单实例内核服务，模型只放在 `local-models` 所在的节点。
- 2 K5 第二条：按方案做。
- 3 K9：修。
- 4 O4：改 websdk，并有一个忽略机制把常见的垃圾文件、文件夹排除在外。
- 5、6 O7：现在已经改名 ext-model-loader，按建议：第三方 action 钉提交，ext-core、ext-fonts 同样修。
- 7 发布：发布 ext-model-loader 1.0.0，签发线上的 `local-models`。
- 8 ext-llm：把当前的 DV 环境（本机 Zone）清理好；别的测试环境 owner 手工清理。
- 9 U9(b)：开放编辑。
  - AICC 原来没有写 `local_first` / `strict_local` 的接口（它们是路由 profile，只在管理员的路由策略里）。owner 12-04 认可的做法：`routing.usecase.set` 在 `zone` 目标上按用途接受可锁定的 `profile`（和 `clear: ["profile"]`），只给管理员（现有 §12.4 规则不变），取值沿用现有的 profile，不加 `local_only` 开关；用途表的行带 `profile`、`profile_source`、`profile_locked`；websdk 类型和 `buckyos ai usecase set --profile` 一起补。

**owner 12-04 对第二轮的答复**：1 按建议（多节点 Zone 先不支持本地模型，0.8.0 再做；不加放置规则）；2 可以接受（内核服务条目不迁移、多余条目不自动删）；7 清掉（原因不再成立时清掉失败）。实施见 §7 末尾。

第一轮的 1–9 条 owner 已答复（见上），问题原文不再保留。O7 钉的提交（12-04 各 ref 指向的提交，已写进工作流）：

| Action | 用在 | 现在的提交 |
| --- | --- | --- |
| `ryand56/r2-upload-action@latest` | build-all:334、ext-core:337、ext-fonts:158、ext-model-loader:251 | 33ebb7a494b3a8a3c5ed2ea6bbdc72e707090317 |
| `dtolnay/rust-toolchain@stable` | agent-daemon:82、build-aios:46、build-linux:55、build-macos:55、build-windows:54、dev-tests:59/225、ext-model-loader:116 | 39008827e6b4319a349e9a42dfc90579dd25f1ca |
| `docker/login-action@v4` | build-aios:41/160/193/220、build-exttool:37/118 | 8aa5831fb8d48d8f76594c7ddde61ae58019f550 |
| `docker/setup-buildx-action@v4` | build-aios:91/166/198、build-exttool:47 | f87e5991a6d7451dcb8d9637bfbc97413f497069 |
| `docker/build-push-action@v7` | build-aios:123/169、build-exttool:59/79 | c3c9e263c25d99ce0380d002d59b67737d91b0dc |
| `docker/setup-qemu-action@v4` | build-exttool:42 | 99012661954931238ded8c8b007157a8430204e1 |
| `denoland/setup-deno@v2` | build-aios:96、build-linux:51、build-macos:51、build-windows:50、config-generator-tests:19、dev-tests:64/113/215 | 22d081ff2d3a40755e97629de92e3bcbfa7cf2ed |
| `pnpm/action-setup@v4` | build-linux:43、build-macos:43、build-windows:42、dev-tests:103/205 | b906affcce14559ad1aafd4ab0e942779e9f58b1 |
| `ilammy/msvc-dev-cmd@v1` | agent-daemon:87、build-windows:59、dev-tests:235 | 0b201ec74fa43914dc39ae48a89fd1d8cb592756 |
| `astral-sh/setup-uv@v6` | ext-core:48/74 | d0cc045d04ccac9d8b7881df0226f9e82c39688e |
| `mxschmitt/action-tmate@v3` | dev-tests:90/698 | 35b54afac29c97fb54faba5b513f8fbd1882f113 |

第二轮新出现、要裁决的：

1. **权重和模型要在同一个节点（多节点 Zone）**（已答：先不支持，0.8.0 再做；安装前拒绝，已实施，见 §7）：Control Panel 把权重下载到它所在节点的 named store（`get_local_named_store`），node_daemon 也只查本节点的 named store，模型又只放在 `local-models` 所在的节点；`control-panel` 和 `local-models` 是两个单实例内核服务，各自按打分放置，在有 Server 节点或多个 OOD 的 Zone 里可能不在一起，那时部署失败（K3 让请求立即失败并给出原因）。单 OOD 的 Zone 不受影响。这是原来就有的多节点限制，不是这次引入的。可选：多节点 Zone 先不支持本地模型（和 0.8.0 一起做），或者加一条“和某服务同节点”的放置规则。建议前者（机制越少越好）。另：`local-models` 也可能落在 Server 节点上（普通放置允许），那里 K7 的修复不生效（Server 读不到用户的 spec）；可以把 `local-models` 限定在 OOD 上。
2. **K2 的条目不迁移**（已答：可以接受，只记录）：节点没了或不再 Ready，内核服务的条目也不迁走，要换由管理员手工删 system-config 里的条目；以前的调度器在一个 Zone 里留下的多余 `local-models` 条目也不自动删（模型取节点 ID 最小的那个、每轮告警）。可以接受吗？要不要调度器删掉单实例内核服务多余的条目？
3. **升级期间的启动申请会丢**（K9 剩下的）：升级本身写 `state: stopped`，升级期间（或刚好之前）的一次 `running` 申请会丢，用户要再发一次请求。
4. **`build-all` 成了硬门槛**（O7）：没钉的 action 合进 main 后 `resolve-ext-tools` 失败，挡住 Linux、macOS、Windows 构建。钉的提交和 `buckyos@0.7.220` 都要手工升，没有 Dependabot。
5. **滚动 tag**（O7，未改未验）：`ext-core-latest`、`agent-daemon-latest` 仍用 `git push --force` 移动；推 tag 的提交不在任何分支上时，可能遇到 ext-model-loader 那次同样的 403。只在 main 的提交上推发布 tag 可以避开。
6. **ext-fonts 上传后不查 R2**：`r2-upload-action` 遇到 HTTP 412 会跳过文件、步骤照样成功；ext-core、ext-model-loader 上传后有 `resolve` 能发现，ext-fonts 没有，要等 build-all 才暴露。可以给 ext-fonts 加一步 `resolve`。

7. **过时的失败原因**（本机 DV 看到）（已答：清掉，已实施，见 §7）：按设计“启动失败带原因进 failed，下次成功启动时清除”。本机 Zone 装上 ext-model-loader 以后，没再被请求的模型一直显示红色 Failed 和“ext-model-loader is not installed on this node”，直到有人用它或点“立即加载”。要不要在原因已经不成立时清掉（比如节点的引擎状态从不可用变成可用时），还是保持现在这样？
8. **ext-model-loader 1.0.0 的 Windows/macOS 发布包没有实跑过**：发布作业只在 Linux 上跑了真实引擎；mlx-serve 的一致性检查要在 Mac 上手工跑（工作流注释里写了）。

我替 owner 做了、请过目的取舍：

- U4 第 2 点选了“安装器拒绝第二个变体”（`model_variant_installed`），理由见 §7。
- U2：CUDA 构建一直下载失败时，模型停在部署失败，不再退到 CPU；重试靠“检测”或退避（失败后 10 分钟才再下载）。`selected` 在多个模型用不同后端时报链上最靠后的那个。
- U9(a)：可见性只给模型 spec 的 `owner_user_id`；local-models 记过的价格和可见性，管理员删了也不再写。
- K11：节点被关掉或不是 Ready 时回 503 `insufficient_memory`（AICC 不在同一个模型上重试）。
- K10：`model.unload` 清掉退避。
- K7：节点读用户的 spec 判断“新的一次申请”，不用冷却期；Server 节点读不到（见 §7）。
- K12：探活不比较 `last_start_at`（见 §7）。
- U10：`retriable` 标志没改；云端 Provider 的 `Retry-After` 超过 2 秒时也立即失败或换模型。
- O12：批准人写 `config_feed:local-models/<发布者 DID>`；未签名的包由订阅项担保、可以装，别的签名者（朋友、自签、陌生人）拒绝；失败只在下次订阅更新或“立即检查”时重试，没有定时重试；管理员停用 ext-model-loader 后订阅什么都不做。
- O2：`resolve` 整份比较发布的清单，任何字段变化都要升版本。
- Desktop：部署的“重试”只给管理员；“选择用途”给所有用户；“放弃”失败的安装没有确认步骤；加了订阅的“立即检查”按钮；`*` 的提示只在 `*` 信用 ≥ 0 时出现。
- O7 第 4 点：钉的 `buckyos@0.7.220` 要手工升。
- K2：有两个 `local-models` 时取节点 ID 最小的（不依赖上报和打分，模型不会来回换节点）；别的节点上运行中的模型实例停掉。
- K5 第二条：`need_host_mb` 只在实例运行中、报告 Ready、`gpu` 档时写；`need_mb` 回到估算时置 0；主机部分放不进内存时不退到 `partial`；主机部分算出来之前绑定的运行中实例会多记一些，停下重绑后正常。
- O4：忽略名单大小写精确匹配，没加 `Icon\r`、`__pycache__`；悬空链接对所有包类型都报 `INVALID_SOURCE`。
- O7：`docker/*` 也算第三方；`build-all` 和 `dev-tests` 都跑 `test_workflows.py`，但只改工作流的 PR 不触发整个 dev-tests。
- U9(b)：profile 来自 admin 的根或上级目录策略时 `profile_source` 也报 `zone`，这时“使用内置设置”发出的 clear 不改变什么；和上层锁冲突报 `policy_denied`；没锁的 `strict_local` 仍可被请求的 `profile` 改掉（原有行为）；界面文案“调度方式”“仅本地”。
- D 顺带看到、没改的通用行为：运行中的 Zone 里 RBAC 和每个节点的网关配置约每 30 秒重新生成一次（节点信息里有内存占用）；模型每次启动、停止、涨内存都会把节点的 `gateway_config`、`gateway_info` 用同样的内容重写一次。

**真实 Zone 验证**：见 §7 末尾的本机 DV 一条；没验证的 K6、K3、U1 部署进度、U3、O12 自动升级、U10 要 GPU 机器或下一个版本（例如 PVE 测试 Zone，或本机测试源发 1.0.1，config_feed §9）。
