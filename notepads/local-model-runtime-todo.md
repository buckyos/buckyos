# 本地模型基础设施 TODO

日期：2026-12-02 立项，代码基线 `0623a4b9f`（cyfs-ndn `0c9c823`）。状态：未实施。owner 已经裁决四轮：Q1–Q14（§6.1）、N1–N8（§6.2）、M1–M8（§6.3）、P1–P6（§6.4），原话都在表里，方案已按四轮裁决重做。现在没有待裁决的问题；几处没有列成问题的取舍记在 §6.5，owner 可以随时改。

目标：BuckyOS 自己管理本地模型的运行。系统按节点的硬件带上合适的推理引擎，下载模型权重，在请求到来时加载模型，空闲后退出并让出资源。对 AICC 来说，这一切只是多了一个地址在 `127.0.0.1` 的 Provider。

相关文档：[AI Center PRD](../product/ai_center/AI_Center_PRD.md) §3.7、§5.4、§8；[调度器](../doc/arch/04_scheduler.md)；[App 安装协议](../doc/App%20安装协议.md)；[PIKG 格式](../doc/pikg/format.md)、[PIKG 类型登记](../doc/pikg/types.md)；[配置订阅 config_feed](../doc/arch/config_feed.md)；[个人音色 TODO](aicc-audio-tts-personal-voice-todo.md)（本地 TTS 后端，分支 `feature/qwen3-tts-server`）；[自定义 Provider 自动探测 TODO](done/aicc-custom-provider-auto-probe-todo.md)；[扩展包跨平台 TODO](opendan-exttools-cross-platform-todo.md)；[协议客户端清单](../doc/aicc/protocol_clients.md)；[用户策略](../doc/aicc/aicc_user_policy.md)；[路径规则](../doc/path_usage.md)；[端口](../doc/port_usage.md)；[接入系统服务的手册](../harness/SKILLS/buckyos-intergate-service/SKILL.md)。

> 文中的文件位置和行号来自 2026-12-02 的调研，动手前以代码为准。`cyfs-ndn/…` 指同级的 cyfs-ndn 仓库，`buckyos-websdk/…` 指同级的 websdk 仓库，其余路径在本仓库的 `src/` 下。

## 0. owner 的想法

2026-12-02 原话：

> 添加本地模型基础设施
>
> - 根据平台（nvidia、amd、纯 cpu、apple chip），携带不同的推理引擎，原理上允许用户选择
> - 下载模型
> - 调度器并按要求加载执行（默认是按需加载），这里会调度到有合适的资源的位置执行
> - 每个模型服务可以设置 idle 退出时间（最少 1 分钟），退出会让出资源，让新的模型可以加载

2026-11-30 看完个人音色实施后定的方向：本地模型要有一个通用的安装管理机制；安装成功后，对 AICC 来说就是加了一个 URL 是 `127.0.0.1` 的 Provider。AICC 不应该知道模型是怎么装的。

## 1. 结论

1. **一个权重模型就是一个标准的 App**（N4、M1）。它有 AppDoc 和 AppId，权重是它的一个子包；“引擎 + 权重”是它在某个节点上的实例。量化会影响效果，所以不同的量化档是不同的 App（M5）。
2. **发布一个权重模型，就是发布一个 App**（M1）。产出是 AppDoc 和子包的 PackageMeta；子包的内容是权重目录的 `cydir`（N3），放在下载服务上，不装进包文件。现在还没有“让别的 Zone 按标识装到我们发布的 App”的发布路径（§3.2）。权重都是官方发布的，所以 AppDoc 用 config_feed 发到 aimeta，和系统支持的模型列表一起更新，安装包里带一份预装的（N2、N5、P1）。
3. **安装走标准的应用安装流水线，不另做一套。** 模型页点“部署”，就是按这个 App 的标识提交一次安装：解析、检查、取内容、校验、交给调度器。卸载和升级检查也用 App 现成的。
4. **每次加载都走一次平台调度器，资源申请和资源分配分开**（Q1、N1）。申请是把这个 App 的 spec 置为 `running`；分配是 `kernel/scheduler` 查实例所在节点的预留账，够就让实例运行，不够就让它继续挂起。实例放在哪个节点也由调度器定：有资源、不排斥的节点都可以（M6）。
5. **新增一个系统服务** `local-models`，在 `system` 角色里（M4）。它做三件事：告诉界面有哪些模型可以装、放不放得下；保管每个模型的运行设置；做推理入口（把请求挂起到实例就绪、数 idle 时间）。它不安装模型，不分配资源，不起引擎进程。
6. **AICC 只看到一个普通的 Provider**，实例名 `local`，地址是 `http://127.0.0.1:3180/kapi/local-models/v1`（M8）。这里的 local 指 Zone 的本地网络。AICC 不为它加任何专用逻辑，价格也不特殊处理（Q8），只修两处对所有 Provider 都成立的问题（§4.11）。
7. **一个本地模型 = 权重 + 推理引擎**（Q2）。两部分分开下载和升级，用户可以给一个模型换引擎。第一期真实的引擎只有 llama.cpp，用上游的预编译包（§3.3），做成扩展包里的在线项，节点只下载自己用的那一份；按硬件自动选后端，管理员可以改。
8. **权重按 chunk 下载、按 chunk 校验、可以续传**，这个能力加在 `CyfsNdnClient` 里（Q4、N7）。文件落在 cache 分区，同时以 Local Link 登记进 named store（N8）；下载完成就等于内容在 named store 里，节点启动模型时从 named store 拿（P2）。下载服务是 cyfs-ndn-dir（M7）：它现在就能按 id 提供对象和 chunk，但还不会把大文件切成 chunk list，在本单里补（§4.6、P3）。
9. **按需加载。** 请求到了入口，实例没在运行就提交申请，请求挂起到实例就绪再转发。AICC 和调用方不需要知道模型是冷的。
10. **idle 退出是进程退出。** 每个模型有自己的 idle 退出时间，最少 60 秒，默认 300 秒。到点后入口把 spec 置为 `stopped`，调度器释放预留，引擎进程退出。
11. **资源不够就等，不抢**（Q7）。等不到的请求得到一个写明原因的错误（N6）。安装前就告诉用户这个模型在当前环境有没有资源启动（M2）。
12. **代价。** 调度器和 node_daemon 各是 5 秒一轮，每次冷启动在模型加载之外最多多等约 10 秒（M3 已接受）。改动落在调度器、node_daemon 和应用安装器上，还跨 cyfs-ndn、websdk 两个仓库，回归面大（§9）。
13. **第二个引擎（TTS）放第二期**，方向是同样的“推理引擎 + 权重”（Q11）。

## 2. 场景与不做

场景：

- **S1 有独显的 PC 或 Apple Silicon Mac，单节点 Zone。** 管理员在模型页点“部署”，等下载完成，之后 Agent、AIWorkspace 通过 AICC 用本地模型。beta 2.2 只有一个节点（M6），这是第一期唯一要验收的场景。
- **S2 没有 GPU 的小主机。** 用 CPU 引擎跑小模型（4B 级的对话模型、向量模型）。
- **S3 隐私用途。** 带 `local_only` 的请求、个人音色，只能落在本地模型上。
- **S4（第二期）OOD 是小盒子，GPU 在另一台节点上。** 调度这一侧已经是按节点做的，缺的是内容怎么到别的节点、入口怎么连过去（§4.13）。

不做：

- **把权重装进 `.pikg` 文件。** 模型是标准的 App，但内容不进包文件：`dir` 形式的包要求带齐每一个 chunk，二十几 GB 的包超过安装暂存的配额，也不符合“下载源是我们的 Named Data 源”（Q5）。模型 App 只按标识安装，内容由子包的 `source_url` 指向下载服务。
- **跨 Zone 发布 App 的通用路径**（发布到 BNS、应用商店、付费）。官方发布的权重不需要它：模型 App 的 AppDoc 走 config_feed（P1）。
- **多节点下把内容送到别的节点。** named store 是 Zone 级的（P2），但现在节点只读得到本机的那一份，实例落在别的节点上时拿不到内容。这是所有 App 共有的缺口，放第二期。
- **在界面上给同一个模型同时装几个量化档。** 底层不拦，界面先拦着（P6）。
- **只为适配硬件的权重变体。** M5 说这种情况可以用子包；现在子包的选择条件只有 OS 和架构，表达不了“有某种 GPU”，第一期每个模型 App 只有一个子包。
- **用户自带权重**（任意 Hugging Face 仓库、Zone 里的 GGUF 文件）。权重都是我们官方发布的（Q10）；AICC 目录里没有的模型也会被归入 `unmatched_models`，不能路由（`frame/aicc/src/provider/inventory.rs:1040-1048`）。
- **自己量化、转换权重格式。** 重打包不改字节。
- **训练和微调。**
- **容器里的 GPU 直通。**
- **镜像下载源、可覆盖的下载源。** 权重的地址写在签过名的 AppDoc 里；引擎沿用 owner 的 D32（`notepads/agent-runtime-browser-todo.md:104`），只用上游官方地址。
- **自己编译引擎。** 某个平台的上游包确实不能用时再议。
- **抢占。** 不为了给新模型让位置而让别的模型提前退出（Q7）。
- **把实时的显存占用写进调度器的输入。** 调度器只看两样静态的东西：节点的容量，和各个实例声明的预留量。实时占用一直在变，写进去会让调度器每轮都认为状态变了（`doc/arch/04_scheduler.md:153-156`）。
- **改变别的 App 的调度行为。** 预留账只对模型 App 生效（M2）。
- **流式。** AICC 统一不流式。入口对响应体原样转发，不为流式做专门的事。

## 3. 现状（2026-12-02 核对）

### 3.1 已有、可以直接用的

| 事项 | 现状 | 位置 |
| --- | --- | --- |
| 安装入口 | 模型页 → 模型详情 → “本地部署”区。目录里标了 `local_deployable` 的模型显示“部署”按钮，按钮恒为禁用，提示“一键部署功能将在后续版本开放” | `frame/desktop/src/app/ai-center/ModelsPage.tsx:262-269`；`datamodel/model-catalog.ts:64` |
| `local_deployable` | 只是一个布尔值，后端没有消费者。目前 8 个，全在 Qwen：`qwen3.8-2.4t-a95b`、`qwen3.8-27b`、`qwen3.6-35b-a3b`、`qwen3.5-397b-a17b`、`qwen3.5-122b-a10b`、`qwen3.5-35b-a3b`、`qwen3.5-27b`、`qwen3.5-4b` | `frame/aicc/src/catalog/schema.rs:136`；`driver_metadata/models/qwen.model.json` |
| App 的起停走调度器 | App 的 spec 在 `users/<owner>/apps/<app_id>/spec`。把它的 `state` 写成 `stopped`，调度器把实例置为挂起，节点上的条目留着，实例仍然绑在原来的节点上；写回 `running`，同一个实例在原节点上恢复运行。Control Panel 的 `apps.start` / `apps.stop` 就是这么做的 | `kernel/scheduler/src/scheduler.rs:886-915、989-1008`；`frame/control_panel/src/app_installer.rs:677-711` |
| App 的 spec 由调度器写 | 调用方提交一份安装计划（`submit_install_plan`），调度器校验后在 `system/app_registry` 里分配名字、主机名和序号，再写 spec 和安装记录。Control Panel 的安装器就是这样提交的 | `kernel/scheduler/src/install_plan_executor.rs:85-176、460-620、963-986`；`frame/control_panel/src/app_install_deployer.rs:58-70` |
| 按标识安装 | Control Panel 的 `apps.inspect` / `apps.submit` 接受“标识”作为来源：把 App 的 DID 解析成 AppDoc，生成安装计划，再按“解析、检查、取内容、校验、准备、部署、激活”几个阶段执行，任务在 TaskMgr 里。这条路是通的 | `frame/control_panel/src/app_install_driver.rs:422-492`；`app_install_planner.rs:178-609`；`app_install_engine.rs:632-953` |
| 子包的选择 | `pkg_list` 里安装器不认识的键，只有显式写了 `selector`（可以是空的）才会被选中，没写的跳过。选中的子包必须钉 PackageMeta 的 ObjId。选中的键一路带到 spec 和节点 | `frame/control_panel/src/app_install_planner.rs:214-305`；`kernel/buckyos-api/src/app_mgr.rs:398-455` |
| 包的内容可以不在包文件里 | 按标识安装时，内容从子包的 `source_url` 取：先取 PackageMeta，再把地址里的 id 换成它的 `content` 的 id 去取内容 | `frame/control_panel/src/app_install_planner.rs:351-514、641-649`；`ndn_download.rs:263-299` |
| `dir` 形式的子包 | PIKG 格式里子包有两种形式。`dir` 是一个 `cydir` 加它的闭包：`cydir` → `cyfile` → chunk list → 不超过 32 MiB 的 `mix256` chunk。子项按 ObjId 引用，对象里的时间固定为 0，所以同一份文件得到同一个 id。websdk 里有构造的代码，Rust 里有校验的代码 | `doc/pikg/format.md:100-134`；`buckyos-websdk/src/pikg/dir.ts:82`；`kernel/buckyos-api/src/pikg/dir_form.rs` |
| 系统的安装对话框 | `/sysdlg/app_installer?identifier=…` 可以按标识打开。它显示检查结果、安全等级和风险等级，确认要输密码，之后显示安装任务的进度 | `frame/desktop/src/sysdlg/app_installer/launch.ts:32-33`、`RealInstaller.tsx`；`doc/pikg/types.md` §2、§4 |
| 安全等级和谁能装 | 按标识安装时，解析证据是“已锚定”就算“可信签名”、走普通安装策略，否则按无签名算。能装的是管理员，或者管理员的读写 Agent（风险等级不是高时） | `frame/control_panel/src/app_install_frontdoor.rs:305-323`；`doc/pikg/types.md` §2、§7 |
| 卸载 | `apps.uninstall`：停实例、等节点清理、把 spec 置为已删除、释放保留的内容。`system/app_registry` 里的分配保留 | `frame/control_panel/src/app_installer.rs:776-899`；`kernel/node_daemon/src/app_loader.rs:3914-4062` |
| 本 Zone 自己登记 AppDoc | Control Panel 把预装 App 和 Agent 运行时的 AppDoc 登记给自己进程里的名字解析，安装器按标识解析时就能找到 | `frame/control_panel/src/app_installer.rs:135-153、3090`；`agent_mgr.rs:2529` |
| 发布 App 的工具 | `buckyos pikg init / build / pack / sign`，在 websdk 里。产出 `.pikg` 文件，里面有 AppDoc 和各子包的 PackageMeta | `buckyos-websdk/cli/modules/pikg.ts` |
| 调度器里的资源字段 | 节点有 `total_memory`、`available_memory`、`total_gpu_memory`、`available_gpu_memory` 和一个通用的 `resources` 表；spec 有 `required_memory`、`required_gpu_mem`；放置前的过滤已经会比较这几项 | `kernel/scheduler/src/scheduler.rs:284-303、360-382、1183-1194` |
| 实例上报 | node_daemon 每 5 秒把实例的状态和端口写到 `services/<AppInstanceId>/instances/<节点>`，90 秒内没更新就算不在了 | `kernel/node_daemon/src/app_mgr.rs:28-75`；`kernel/buckyos-api/src/app_mgr.rs:100-117` |
| node_daemon 管原生进程 | 运行时类型有 `Docker`、`HostScript`、`Agent`、`NativeAgent`、`NativeScript`、`Vm`。两种原生的共用一套进程管理：记录在 `local/app_native/<key>.json`，端口能连上算就绪（宽限 120 秒），失败后 5 到 300 秒退避 | `kernel/node_daemon/src/app_loader.rs:176-190`；`native_app.rs` |
| 安装前的能力检查 | AppDoc 的 `req_capbilities` 可以写 `memory`、`gpu.memory`。安装器生成计划时拿它和目标节点的 `devices/<节点>/info` 比，不满足就报“目标不支持”并拦住安装 | `kernel/buckyos-api/src/app_doc.rs:25-27`；`frame/control_panel/src/app_install_driver.rs:2035-2103`；`app_install_planner.rs:326-336`；`app_install_engine.rs:804-820` |
| `local_inference` 实例 | 实例的 `provider_type` 只来自设置。`LocalInference` 得到隐私 `Local`、信任 `Verified`，满足 `local_only`、`strict_local`；模型页的 `providers[].local` 也由它得出 | `kernel/buckyos-api/src/aicc_client.rs:5540`；`frame/aicc/src/service/inference.rs:1521-1615`；`routing/policy.rs:404-411` |
| 实例管理 RPC | `provider.add`（先做一次真实发现，失败即拒绝；重名报错）、`provider.update`（带 `settings_revision`）、`provider.delete`、`provider.refresh_models`、`service.reload_settings` | `frame/aicc/src/service/management.rs:616-915` |
| 发现周期 | 每次设置重建时探测全部实例；`auto_sync_models` 默认开，每 15 分钟一次，失败后 5 秒到 5 分钟退避；成功的结果存为“上次可用库存” | `frame/aicc/src/provider/runtime.rs:255-350、714-734` |
| OpenAI 兼容发现 | `GET {base_url}/models`，30 秒超时。发现到的模型可以带目录身份、API 类型、不支持的特性 | `provider/builtin/openai_responses_compatible.rs:479-501`；`provider/inventory.rs:423-449`（`DiscoveredModel`） |
| 本地 TTS 的先例 | Known Provider `vllm-omni`（默认 `http://127.0.0.1:8091/v1`）+ 协议客户端 `legacy-openai-audio`；后端是 `src/tools/qwen3_tts_server/`（Python，`setup.sh` 建 venv、从 Hugging Face 取钉了提交的权重） | `driver_metadata/known-providers/vllm-omni.known-provider.json`；[个人音色 TODO](aicc-audio-tts-personal-voice-todo.md) |
| 服务间寻址 | `http://127.0.0.1:3180/kapi/<服务>`：本节点有实例就转到它的端口，否则经 RTCP 转到实例所在节点。路径不改写，响应超时 900 秒 | `rootfs/etc/boot_gateway.yaml:212-213、444-476`；`kernel/buckyos-api/src/runtime.rs:2941-2993` |
| 接入一个系统服务 | HomeStation（端口 4130）是完整的例子：crate、`bucky_project.yaml`、buckyos-api 常量、`system_config_builder.rs` 的 `add_homestation`、`rbac_config.rs`、停止脚本、端口表 | `harness/SKILLS/buckyos-intergate-service/SKILL.md`（其中“在 `boot.template.toml` 加 RBAC”已过时，角色现在在 `rbac_config.rs`） |
| 扩展包的在线项 | 包的清单里声明一个上游归档（`https` 官方地址、SHA256、字节数、`zip` 或 `tar.gz`、按平台分条目）。节点收到请求才下载，校验后原子替换，进度写在 `nodes/<节点>/ext_tools/<包>` 下。`ext-fonts` 是只有在线项、`auto: false` 的数据包 | `doc/pikg/format.md:185-281`；`kernel/buckyos-api/src/ext_tools_install/online.rs`；`kernel/node_daemon/src/ext_tools.rs`；`publish/exttool/ext-fonts/ext-manifest.json` |
| 触发某个节点下载在线项 | 写 `nodes/<节点>/ext_tools_online/<在线项>`，node_daemon 的扩展包对账循环（15 秒一轮，下载时 2 秒一轮）去取 | `frame/control_panel/src/ext_tools_mgr.rs:345-367`；`kernel/node_daemon/src/ext_tools.rs:32-35` |
| 长任务进度 | TaskMgr 任务的 `progress` 用 `{bytes:{completed,total}}`，schema 声明 `system_notify = progress` 后出现在桌面托盘 | `frame/control_panel/src/download_mgr.rs:428-468`；`frame/desktop/src/shared/activity/taskProgress.ts:12-36` |
| 配置订阅 | config_feed：每份配置是一个 Named Object，发布者用 Ed25519 签名，客户端按信用表验签、按 ObjId 核对内容；有预装版本，断网不影响使用；节点上可以用本机测试文件指向自己的源。按命名空间分，AICC 用 `aicc`。官方源 `https://aimeta.buckyos.org` 是一台跑 cyfs-gateway 的主机 | `doc/arch/config_feed.md`；`kernel/config_feed/` |
| NDN 取对象 | `CyfsNdnClient`：对象 id 写在 URL 路径里（O-Link），写法是 `类型:十六进制`。取回的 FileObject、chunk list 按 ObjId 重新算一遍；chunk list 里的每个 chunk 整块读进内存、校验通过才写盘。对方是不发 `cyfs-*` 响应头的普通静态服务器也能取 | `cyfs-ndn/src/ndn-toolkit/src/cyfs_ndn_client.rs:360、751-783、1112-1135、1370-1429` |
| 大文件的切法 | 超过 32 MiB 的文件切成 32 MiB 的 `mix256` chunk（SHA256 加长度），FileObject 的 `content` 是一个 `clist`。40 GB 约 1280 块，chunk list 约 100 KB | `cyfs-ndn/src/ndn-toolkit/src/tools.rs:232-383`；`ndn-lib/src/chunk/chunk_list.rs:22-74` |
| Local Link | named store 可以不拷贝内容，只记“这个 chunk 是某个本地文件的某一段”。别人来取这个 chunk 时直接从文件的那一段读。`pull_to_local_file_with_named_store` 取完一个文件后就是这样登记的 | `cyfs-ndn/src/named_store/src/named_store.rs:375-419`；`cyfs_ndn_client.rs:762、2164-2204` |
| 按 chunk 跳过已有内容的先例 | node_daemon 取扩展包时，本地 named store 已有的 chunk 不再取。这是现有代码里唯一做到 chunk 级续传的地方 | `kernel/node_daemon/src/ext_tools.rs:641-674` |
| cyfs-ndn-dir 按 id 提供内容 | 一个只读的 HTTP 服务（GET、HEAD），aimeta 用的就是它。路径的第一段是 ObjId 时按 id 取：chunk 返回字节；对象带 `resp=raw` 返回 JSON。`local-link` 模式下文件留在原地，不拷进 store | `cyfs-ndn/src/ndn-toolkit/src/cyfs_ndn_dir_server.rs:292-306、397-555`；`cyfs-ndn/doc/ndn_dir_router 需求.md` |

### 3.2 缺的

发布和安装：

| 事项 | 现状 | 位置 |
| --- | --- | --- |
| 跨 Zone 发布一个 App | 没有。现在的“发布”是做出 `.pikg` 文件交给对方，或者上自己 Zone 的货架。没有工具把 AppDoc 放到别的 Zone 能按标识解析到的位置；桌面没有应用目录，安装向导只能选 `.pikg` 文件 | `doc/pikg/types.md:270`；`frame/control_panel/src/app_shelf.rs:115-216`；`frame/desktop/src/app/app-service/pages/InstallWizard.tsx:19-23、109-110` |
| 按标识解析时去哪里找 | `did:bns` 走 BNS 或对方站点的 `/.well-known/app.json`，`did:web` 走 `https://<主机>/.well-known/app.json`。我们自己发布的 App 现在都不在这些位置上，靠的是本 Zone 登记 | `frame/control_panel/src/app_install_resolver.rs:357-483` |
| 本 Zone 登记只在 Control Panel 里有效 | 登记写进的是 Control Panel 进程内的解析表，别的服务不能替安装器登记。Control Panel 现在也不是 config_feed 的使用者，它只管订阅源和信用表的设置 | `frame/control_panel/src/app_installer.rs:135-153`；`config_feed_settings.rs` |
| 安装时取内容 | 在 Control Panel 进程里取，存进它所在节点的 named store。整个请求默认 30 秒超时，不能续传，进度只到阶段；不认 `cydir`；计划里内容的形式写死成“归档” | `frame/control_panel/src/ndn_download.rs`；`app_install_planner.rs:478-506`；`cyfs-ndn/src/ndn-toolkit/src/cyfs_ndn_client.rs:1566-1569` |
| 内容到别的节点 | 没有。App 的包不会从 Control Panel 所在的节点送到实例所在的节点，只有扩展包有这样的拷贝 | `kernel/node_daemon/src/ext_tools.rs:598-674` |
| 安装时指定的节点 | 计划里的目标节点只用来做检查，不影响调度器把实例放在哪 | `kernel/scheduler/src/install_plan_executor.rs:662` |
| `dir` 形式给谁用 | 只有 AIWorkspace 的包可以用，别的类型用了会被拒绝。格式文档把“给别的类型开放”列为兼容变更 | `kernel/buckyos-api/src/pikg.rs:1225-1231`；`doc/pikg/format.md:22` |
| 包文件的大小 | 从 `.pikg` 文件安装要先放进暂存区，配额是每个账号 8 GiB、每个 Zone 16 GiB | `frame/control_panel/src/app_staging.rs:52-53` |
| 节点上安装包 | package-lib 一律把内容当 tar.gz 解开，放到 `bin/pkgs/<包名>/<PackageMeta 的 id>/` | `cyfs-ndn/src/package-lib/src/env.rs:770-792、928-967` |
| 能力检查用的数 | 来自 `DeviceInfo`，显存只有第 0 块 NVIDIA 卡的（见下面的“硬件探测”），AMD 和 Apple 的机器上是错的 | `frame/control_panel/src/app_install_driver.rs:2035-2103` |
| 内容的保留和释放 | 记账时把不是 chunk list 的内容都当成单个 chunk。升级后保留上一个版本的包内容用来回退，对几十 GB 的权重就是占两份磁盘 | `frame/control_panel/src/buckets.rs:124-152`；`doc/pikg/types.md` §10 |
| 新增一种包类型的门槛 | 类型登记文档要求新类型同时给出：子包键和形式、payload 清单、检查到卸载各用什么方法、大小上限、内容类别、reader 的类型约束、样例和拒绝向量 | `doc/pikg/types.md` §6 |

平台调度：

| 事项 | 现状 | 位置 |
| --- | --- | --- |
| 资源账 | 调度器不记已经放下的实例占了多少。每个 App 的需求写死成 50 MHz、32 MiB，GPU 需求恒为 0；节点的可用内存取自设备上报的实时值，最多旧 35 秒；判断 spec 有没有变时不比较 GPU 字段。所以过滤里虽然有显存这一项，现在不起作用 | `kernel/scheduler/src/system_config_agent.rs:34-35、55-79、118-121`；`scheduler.rs:935-941` |
| 恢复运行不查资源 | 挂起的实例恢复运行时不过任何过滤，直接置为运行 | `scheduler.rs:989-1008` |
| 放不下会卡住整轮 | 没有节点放得下一个 spec 时，这一轮调度整体作废，什么都不写；每 5 秒重试，别的调度也一起被挡住，直到这个 spec 被改掉 | `scheduler.rs:1109-1117`；`system_config_agent.rs:3234-3240` |
| 能放实例的节点 | 只有 OOD 和 Server 两种节点。带独显的桌面机多半是 Desktop 类型，被排除 | `scheduler.rs:1175-1177` |
| 指定节点 | spec 上没有可用的“放到某个节点”字段。按节点名的亲和只给原生运行的 Agent 用 | `system_config_agent.rs:122`；`scheduler.rs:1197-1201` |
| 立即调度 | 没有。调度器 5 秒一轮，node_daemon 5 秒一轮，都没有被唤醒的入口。node_daemon 一轮里要等所有实例的检查都结束，一个慢的部署会拖住别的 | `system_config_agent.rs:3354`；`kernel/node_daemon/src/node_daemon.rs:1466、1551` |
| 模型没有现成的 App 类型 | App 类型只有系统服务、容器应用、网页、Agent 和几种不起服务的包。按类型分支的代码分布在 buckyos-api、Control Panel、调度器、node_daemon、websdk 和桌面里（清单见 L0-3）。AppDoc 要求非系统服务的 App 至少带一个包，包名在 AppId 的名字空间里、版本等于文档版本。AppId 是 App DID 的主机名写法 | `kernel/buckyos-api/src/app_doc.rs:38-50、870-935`；`kernel/scheduler/src/install_plan_executor.rs:136-175`；`kernel/buckyos-api/src/app_identity.rs:6-58` |
| App 的运行方式 | 只有 Agent 和带脚本包的 App 可能原生运行，其余一律进容器 | `kernel/scheduler/src/app.rs:51-64` |
| App 作为任意原生进程 | 没有。原生运行只有两条固定的路：`NativeAgent` 只跑 `opendan`，`NativeScript` 只跑节点自带的 Deno | `kernel/node_daemon/src/app_loader.rs:1540-1547、1786-1801` |
| node_daemon 为 App 取内容 | 没有。App 的包要求事先已经在本地 named store 里；node_daemon 唯一会从别处取内容的是扩展包 | `cyfs-ndn/src/package-lib/src/env.rs:706-768`；`kernel/node_daemon/src/ext_tools.rs:586-717` |
| 找到一个 App 实例 | `/kapi/<id>` 不认 App（Agent 例外）；`frame` 角色的服务读不了 `services/<App>/instances/*` | `system_config_agent.rs:1172、1316-1330`；`kernel/buckyos-api/src/rbac_config.rs:146-147` |
| 硬件探测 | `DeviceInfo` 只用 NVML 读第 0 块 NVIDIA 卡；AMD、Intel 只有名字没有显存；Apple GPU 没有；不支持多卡。另有一个没验证的疑点：Linux x86_64 的发行构建是静态 musl，可能根本 `dlopen` 不了 NVML | `buckyos-base/src/name-lib/src/device.rs:500-575` |
| 平台级的按需启动 | 没有。网关对没起来的服务回 503，没有唤醒钩子。“请求来了才启动”只能由一个常驻的入口来做 | `rootfs/etc/boot_gateway.yaml:263-266` |

权重和下载：

| 事项 | 现状 | 位置 |
| --- | --- | --- |
| 断点续传 | 哪条下载路径都不能续传。在线项是一次 HTTPS GET、总时限 2 小时、失败删文件（owner 当时对 Chromium 量级定了“不做”，Q47）。`CyfsNdnClient` 取 chunk list 是串行的，一块一个请求，中途失败后文件留在原地，重来时从头覆盖；它的默认超时 30 秒管的是整个请求；进度只有“一个 chunk 完成了” | `ext_tools_install/online.rs:150-159、679-741`；`cyfs_ndn_client.rs:396、2005-2049` |
| Local Link 不能边下边记 | 一条 Local Link 的校验值盖的是整个文件：文件长度，加头、中、尾各 4 KiB 的采样。文件还在写的时候，先记下的链接会随着后面的写入失效。所以链接只能在文件完整之后一次记完，续传的进度要另外记 | `cyfs-ndn/src/ndn-lib/src/chunk/hasher.rs:211-274`；`named_store/src/named_store.rs:749-802` |
| 取 `cydir` | 客户端不支持，`pull()` 对 `cydir` 返回 Unsupported；只有“把已经在本地 store 里的目录拷出来” | `cyfs_ndn_client.rs:1566-1569`；`named_store/src/ndm.rs:1101-1155` |
| 用库函数算的 `cyfile` / `cydir` id 不能重现 | `cacl_file_object` 把文件的修改时间和本地文件名写进 FileObject，同一份字节在两台机器上得到不同的 id；`cacl_dir_object` 存的是内嵌文件对象的形式，远端取回时按 id 校验不过。所以发布不能直接用这两个函数，要按 PIKG 的 `dir` 形式做（§3.1） | `cyfs-ndn/src/ndn-toolkit/src/tools.rs:232-383、451-587`；`ndn-lib/src/dirobj.rs:111-136` |
| 把大目录做成 Named Data 的工具 | cyfs-ndn 里只有库函数，没有命令行。`buckyos pikg` 会构造 `dir` 形式的闭包，但它是把 chunk 打进 `.pikg` 文件。cyfs-ndn-dir 能对一个目录做对象化而且不拷贝文件，但有下一行的问题。现有的官方大文件（扩展包种子、paios 镜像）走的是普通 HTTPS 加 SHA256 清单 | `cyfs-ndn/src/ndn-toolkit/src/tools.rs`；`buckyos-websdk/src/pikg/dir.ts`；`src/tools/prepare_ext_tools.py:39` |
| 官方权重源 | 没有。aimeta 现在只发布配置的 JSON。下载服务按 M7 就是 cyfs-ndn-dir，对照代码它还差四处：每个文件整个算成一个 chunk；目录里的 FileObject 没有单独存进 store；对象化的结果是否符合 `dir` 形式没有验证过；PackageMeta 这样的任意对象不能按 id 取。另外 Range 请求只认起点。细节在 §4.6 | `cyfs-ndn/src/ndn-toolkit/src/cyfs_ndn_dir_server.rs:982-984、1169-1193、1662-1667` |
| 一个可以按路径打开的权重文件 | named store 自己存的 chunk 按 id 分散在几个目录里（`storage/named_store.json` 配了 3 个），拼不成一个连续的文件。引擎要的普通文件只能直接取到本地路径，再用 Local Link 登记 | `kernel/buckyos-api/src/runtime.rs:388-416`；`cyfs-ndn/src/named_store/src/ndm.rs:618-628` |
| 部署用的元数据 | AICC 的目录里没有权重来源、量化档、文件大小、内存需求、引擎兼容性。`ModelSemantics` 是 `deny_unknown_fields` | `frame/aicc/src/catalog/schema.rs:133-160` |

AICC：

| 事项 | 现状 | 位置 |
| --- | --- | --- |
| 谁能登记 Provider 实例 | 要对 `obj://config/services/aicc/settings` 有写权限：管理员用户、`kernel` 角色、`system` 角色有；`frame` 角色的服务没有 | `kernel/buckyos-api/src/rbac_config.rs:135-149、321-340` |
| 实例凭据 | 必须有非空的 `inline_secret`，即使后端不鉴权 | `frame/aicc/src/service/settings_runtime.rs:333-357` |
| 启动时发现失败的实例 | 没有“上次可用库存”、也没有配置的静态列表时，这个实例不会进运行时，`provider.refresh_models` 返回未知实例。只有下一次设置重建或重启 AICC 才恢复。个人音色 DV 的第 1 条发现就是这个 | `service/settings_runtime.rs:226-238`；`runtime/mod.rs:289-304、595-616` |
| 冷启动、并发、排队 | AICC 没有“模型正在加载”的概念，也没有按 Provider 的并发上限和排队 | — |
| 模型标识 | `provider_model_id` 不能含 `:` 和 `@`。Ollama 式的 `name:tag`、带量化后缀的名字匹配不上目录 | `frame/aicc/src/model/mod.rs:1798-1811`；`catalog/mod.rs:726-768` |
| 价格 | 本地模型没有价格项。没有价格的模型，受策略限制的账号不能用。按 Q8 不特殊处理 | `frame/aicc/src/policy/pricing.rs:268-284`；`policy/mod.rs:288-290` |
| 按模型选协议客户端 | 一个实例可以挂一个默认客户端加若干额外客户端，但发现结果不能给单个模型指定客户端，只能在 Provider Rules 里按规则指定 | `frame/aicc/src/catalog/schema.rs:1034`；`protocol/binding.rs:117-126`；`provider/inventory.rs:423-449` |

### 3.3 上游引擎：llama.cpp

Release `b12939`（2026-12-03 UTC）的预编译包，与本单相关的：

| 平台 | 后端 | 归档 | 约 |
| --- | --- | --- | --- |
| linux-x86_64 | CUDA 12.8 / 13.5 | `llama-<b>-bin-ubuntu-cuda-{12.8,13.5}-x64.tar.gz`，另有 `cudart-llama-<b>-bin-ubuntu-cuda-*.tar.gz` | 220 MB，cudart 420–570 MB |
| linux-x86_64 | ROCm 10.0 | `llama-<b>-bin-ubuntu-rocm-10.0-x64.tar.gz` | 290 MB |
| linux-x86_64 / aarch64 | Vulkan | `llama-<b>-bin-ubuntu-vulkan-{x64,arm64}.tar.gz` | 30 MB |
| linux-x86_64 / aarch64 | CPU | `llama-<b>-bin-ubuntu-{x64,arm64}.tar.gz` | 20 MB |
| windows-x86_64 | CUDA 12.4 / 13.5 | `llama-<b>-bin-win-cuda-{12.4,13.5}-x64.zip`，另有 `cudart-llama-bin-win-cuda-*.zip` | 220–360 MB，cudart 370–410 MB |
| windows-x86_64 | ROCm 10.0 / Vulkan / CPU | `…-win-rocm-10.0-x64.zip`、`…-win-vulkan-x64.zip`、`…-win-cpu-x64.zip` | 300 / 36 / 24 MB |
| darwin-arm64 | Metal | `llama-<b>-bin-macos-arm64.tar.gz` | 16 MB |
| darwin-x86_64 | CPU | `llama-<b>-bin-macos-x64.tar.gz` | 12 MB |

- 二进制都挂在 `b<编号>` 的预发布上。稳定版 `v1.1.0`（2026-11-26）的 Release 里只有一个 `nightly-tag.txt`，内容是 `b12774`，也就是稳定版对应的构建。在线项钉稳定版指向的编号；上表取自最新的 `b12939`，`b12774` 的归档名和大小要重新核对。
- `llama-server` 的这些参数在 `tools/server/README.md` 里核对过：`--list-devices`（列出可用设备后退出）、`--device`、`--gpu-layers`（默认 `auto`）、`--fit`（默认开：按设备内存调整没指定的参数）、`--ctx-size`、`--parallel`、`--host`（默认 `127.0.0.1`）、`--port`、`--api-key-file`、`--offline`、`--embedding`、`--rerank`、`--no-ui`（关闭自带的聊天页面）、`--api-prefix`（给所有路径加一个前缀）。`GET /health` 不校验 key，模型加载期间返回 503。
- `llama-server` 自带一个多模型的路由模式（`--models-dir`、`--models-max`），按需加载，每个模型一个子进程。本单不用它：它仍标为实验性，没有按空闲时间退出，而且我们要管的不只是 llama.cpp。
- 还提供 OpenVINO、SYCL（Intel）的包，第一期不带。

### 3.4 L0 核对结论（2026-12-02）

| # | 结论 | 位置 |
| --- | --- | --- |
| L0-1 | `provider.add` 先做一次真实发现，失败就拒绝，但**空库存可以**（`data` 是空数组也算成功）。`standard-models` 发现只读每项的 `id`（和可选的 `object`），身份、API 类型、不支持的特性、上下文长度都不读；`DiscoveredModel` 有这些字段，但只有 `aicc-models` 发现会填。`qwen3.5-4b` 在目录里精确、唯一地匹配；`qwen3.5-4b-q8_0` 不满足后缀规则，进 `unmatched_models`。没有 Provider Rules 的思考档位变体时，模型只能按精确名调用，`llm.<spec>` 的用途路由不到它。按模型选协议客户端只能在 Provider Rules 里写。`max_context_tokens` 只用于路由过滤、用途准入和 `models.list`，请求构造不用；没有按实例或按发现结果覆盖它的办法（`capability_limits` 是 Rules 里的静态值，`instance_rules.catalog` 只给 `custom`）。同一实例下两个模型对到同一个目录模型：不去重，各自成为候选，`models.list` 把它们列在同一个目录模型的 `providers[local].exact_models` 下。启动时发现失败的实例不进运行时、不重试，`refresh_models` 报未知实例。`HTTP request failed` 只在没收到响应时出现（连不上、超时），原因被丢掉；非 2xx 的 OpenAI 错误体已经解析，但聊天补全不带 `http_status`。`local-models` 要放进 `system` 角色才能写 AICC 设置 | `frame/aicc/src/service/management.rs:616-652`；`provider/builtin/openai_responses_compatible.rs:407-501`；`provider/inventory.rs:421-449、876-942`；`provider/runtime.rs:714-733`；`protocol/transport.rs:522-530`；`kernel/buckyos-api/src/rbac_config.rs:144` |
| L0-2 | 用 `ggml-org/Qwen3.5-0.8B-GGUF`、`Qwen3.5-4B-GGUF`（Apache-2.0；Qwen 官方没有 3.5 的 GGUF 仓库）在 CPU 上实测 `llama-server` b12774：思考默认开，回在 `reasoning_content`；关掉用 `reasoning_effort:"none"` 或 `chat_template_kwargs.enable_thinking:false`。工具调用、`response_format` 的 JSON Schema 都可以。图片输入要 `--mmproj`，没有时 500 “image input is not supported”。向量要 `--embeddings`，否则 501。请求里的 `model` 写错也照常回答。401 的错误体里 `code` 是数字。默认日志里没有请求正文 | 本机实测；权重在 `/home/lzc/projects/local_models/gguf/` |
| L0-3 | 所有按 App 类型分支的地方已列全（buckyos-api、Control Panel、调度器、node_daemon、桌面、websdk）。按标识安装时计划里的内容形式写死成“归档”；取内容阶段判断 `cydir` 在不在只看目录对象本身，要改成按闭包判断（`is_object_stored`）。本 Zone 用 `register_app_doc_authority` 登记的 AppDoc 得到 Authority 级证据，即“已锚定”“可信签名”，要在安装执行器启动前重新登记。不自动启动的安装，最后一步等的是调度器执行完，不等实例；spec 以 `stopped` 创建时调度器**不建实例**。Control Panel 重启后从持久化的阶段接着做，取内容阶段会整段重来（所以续传靠下载接口自己）。`buckets.rs` 把不是 chunk list 的内容当成一个 chunk，`cydir` 会在准备阶段失败。调度器写 spec 用带版本的 `exec_tx`，`apps.start` 不改 `enable` | `frame/control_panel/src/app_install_planner.rs:489-496`；`app_install_driver.rs:1817-1848`；`app_install_frontdoor.rs:305-324`；`buckets.rs:125-153`；`kernel/scheduler/src/install_plan_executor.rs:601-605` |
| L0-4 | `ensure_run_item_state` 在目标是停止、实例不存在时不部署。一个慢的部署会拖住 node_daemon 的下一轮，要放后台。`native_app.rs` 的就绪只看端口能不能连上；进程用 `setsid` 起，没有父进程退出信号和 Job Object，node_daemon 重启后按记录里的 pid 和启动时间接管。请求在线项写 `nodes/<节点>/ext_tools_online/<在线项>`，状态读 `ToolsRoot::online_record`，不要直接调安装函数 | `kernel/node_daemon/src/run_item.rs:214-227`；`node_daemon.rs:1466、1473-1503`；`native_app.rs`；`service_pkg.rs:1004-1066` |
| L0-5 | App 的 `ServiceSpec` 在 `create_service_spec_by_app_config` 里生成，需求写死；`is_spec_changed` 只比较状态、实例数、CPU、内存、亲和和是否要容器。`NodeItem.resources` 目前只有 thunk_runner 在读，会被当成 thunk 的容量。挂起的实例恢复运行不做检查。没有节点放得下时整轮作废；改成跳过以后，因为快照会持久化，被跳过的 spec 不会再被重试，要有自己的重试。端口：只有 `www` 按 App 序号分配，别的服务名用声明的端口，会冲突。`nodes/<节点>/` 下不能有以 `/config` 结尾的键 | `kernel/scheduler/src/system_config_agent.rs:86-126`；`scheduler.rs:922-1117` |
| L0-6 | b12774 的 Linux 包要求 glibc ≥ 2.34，库用 `$ORIGIN` 找；没有 GPU 时 `--list-devices` 输出 `(none)`，不列 CPU。各包的 SHA256 和字节数从 GitHub 的 Release API 取，在 L2-1 逐个下载核对 | 本机实测；`gh api repos/ggml-org/llama.cpp/releases/tags/b12774` |
| L0-7 | 本机（PVE 宿主）没有 GPU，RTX 3060 直通在 `win11gamer`。Linux 上 `/sys/class/drm` 和 `nvidia-smi` 都是执行外部程序或读文件，静态 musl 构建也能用 | 本机 |
| L0-8 | 见 §3.1、§3.2 已列的 cyfs-ndn 事实。另外：`CyfsNdnClient` 的 future 不是 `Send`；named store 有 `add_chunk_by_link_to_local_file`、`remove_chunk`、`put_object`、`pin`/`unpin`、`is_object_stored`（递归查闭包）、`query_chunk_state`（读 Local Link 的路径和范围）。cyfs-ndn-dir 做出的 `cydir` id 取决于根目录的名字，PIKG 的 `dir` 形式用子包的键（`model`）当根目录名 | `cyfs-ndn/src/named_store/src/ndm.rs:652、823、872、1239、1337、1368` |
| L0-9 | `FeedConsumer` 只要实现三个方法；条目文件要有整数 `schema_version` 和一个字符串 id 字段；官方源没发布某个命名空间时按 `NotPublished` 计为成功，不报错。Control Panel 已经链接 config_feed，但自己没有订阅实例 | `kernel/config_feed/src/consumer.rs`；`publish.rs:36-54`；`frame/aicc/src/settings/metadata_feed.rs` |
| L0-10 | 安装任务的进度只到阶段百分比；`download_mgr.rs` 已有按字节的进度加托盘通知的写法，照抄即可 | `frame/control_panel/src/download_mgr.rs:428-469` |
| L0-11 | `buckyos pikg` 的种类表在 `cli/modules/pikg.ts:93-94`；`dir` 形式和 `source_url` 只对 aiws 开放（`src/pikg/graph.ts:78、106`）；`walkDirClosure` 可以直接用来校验闭包。CLI 测试引用 `dist`，要先重建 | `buckyos-websdk/src/pikg/dir.ts:82、176`；`appdoc.ts:570` |

## 4. 方案

### 4.1 总体

发布（官方做，每个权重模型一次）：

```text
权重目录 ──对象化──> cydir（下载服务 cyfs-ndn-dir 上，按 id 提供对象和 chunk）
                        │
标准的 App 工件：AppDoc（类型 model） ─pkg_list.model─> PackageMeta ─content─> cydir
                        │
AppDoc + PackageMeta ──官方签名──> config_feed 的 local-models 命名空间（aimeta）
```

安装（每个 Zone，标准的应用安装流水线）：

```text
模型页“部署” ─> Control Panel 的 apps.inspect / apps.submit（按这个 App 的标识）
   解析 AppDoc ─> 生成安装计划 ─> 批准 ─> 取内容 ─> 校验 ─> 提交给调度器 ─> 完成
                                          │
                 PackageMeta 和 cydir 的闭包从下载服务取，按 chunk 校验、可续传
                 文件落在 cache 分区，同时以 Local Link 登记进节点的 named store
```

推理请求：

```text
应用 / Agent / AIWorkspace ──kRPC──> AICC ──路由──> "qwen3.5-4b@local"
                                       │ openai-chat-completions，Bearer <local-models 的 key>
                                       ▼
   http://127.0.0.1:3180/kapi/local-models/v1/chat/completions
                                       ▼
   local-models 的入口：按请求里的 model 找到模型 App
        │ 实例在运行：直接转发
        │ 实例没在运行：把 App 的 spec 置为 running（资源申请），请求挂起
        ▼
   kernel/scheduler：查实例所在节点的预留账，够就把实例置为运行（资源分配），不够就让它继续挂起
        ▼
   node_daemon（实例所在节点）：起引擎进程 llama-server，只监听 127.0.0.1
        ▼
   入口看到引擎就绪，把挂起的请求转过去
```

各组件各管一段：Control Panel 的安装器管“装和卸”；`local-models` 知道“哪个模型现在要用、空闲了多久”；调度器知道“哪个节点还有多少资源”；node_daemon 知道“这台机器上有什么硬件、进程怎么起”。它们只通过 system-config 里的键交换信息。

### 4.2 名词

| 名词 | 含义 |
| --- | --- |
| 推理引擎（引擎） | 一种推理程序，例如 llama.cpp 的 `llama-server` |
| 后端 | 引擎用哪种加速：`cuda`、`rocm`、`vulkan`、`metal`、`cpu` |
| 引擎构建 | 同一个引擎针对某个平台和后端的一份二进制，例如“llama.cpp × CUDA 13.5 × linux-x86_64” |
| 权重模型 | 一份可以安装的权重，通常是某个模型的一个量化档。它有一个权重格式，决定哪些引擎读得了它 |
| 模型 App | 一个权重模型在平台里的形态：一个类型为 `model` 的 App，有 AppDoc、AppId 和 spec |
| 权重子包 | 模型 App 的 `pkg_list` 里键为 `model` 的子包。它的 PackageMeta 的 `content` 是权重目录的 `cydir` |
| 实例（模型服务） | 模型 App 的实例：某个节点上的“引擎 + 权重”。运行时是一个引擎进程。原话里的“模型服务”就是它 |
| 内存池 | 记账的单位。一块独立显卡的显存是一个池，系统内存是一个池 |
| 预留 | 一个运行中的实例在各个内存池里占的量。调度器按预留记账，不看实时占用 |
| 资源申请 / 资源分配 | `local-models` 把 spec 置为 `running`；调度器把实例置为运行 |
| 下载服务 | 一个 cyfs-ndn-dir，按对象 id 返回对象和 chunk（N5、M7） |

### 4.3 模型在平台里是什么

N4、M1、M5 的说法，对到平台对象上：

| owner 的说法 | 平台对象 |
| --- | --- |
| 一个权重模型 = 一个 appid；发布一个权重模型相当于发布一个 App | 一个标准的 App：AppDoc（类型是新增的 `model`）、AppId、`users/<所有者>/apps/<AppId>/spec` |
| 量化会影响效果，用不同的 appid | 一个量化档一个 App |
| 只为适配硬件的变体可以用子包 | 同一个 App 的多个子包，按子包的 `selector` 选。第一期不做（§2） |
| 引擎 + 权重 = app_instance | 这个 App 的实例：`nodes/<节点>/config` 里 `apps` 的一项，运行时是一个引擎进程 |
| 占用指定 node 的资源 | 实例在那个节点的内存池里的预留 |

**一个模型 App 由三样东西组成，都是 App 现有的工件：**

- **AppDoc。** DID 照我们发布别的 App 的写法：`did:bns:<名字>.buckyos`，所有者和作者是 `did:bns:buckyos`（Jarvis 是 `did:bns:jarvis.buckyos`，`apps/jarvis_agent/dapp_meta/app.json`）。`app_type` 是 `model`。它声明一个服务端口给引擎监听用，不申请任何权限，不挂载用户数据。`pkg_list` 里只有一个子包，键是 `model`。
- **权重子包的 PackageMeta。** 用 PIKG 格式里已经定义的 `dir` 形式（`doc/pikg/format.md` §2.1）：`content` 是权重目录的 `cydir` id，`size` 是总字节数。`pkg_list.model` 里写 `pkg_id`、`pkg_objid`（钉住这份 PackageMeta）、`source_url`（指向下载服务上的这份 PackageMeta），以及一个空的 `selector`。空的 `selector` 表示不限平台；不写的话，安装器不会选一个它不认识的键（§3.1）。
- **权重的内容。** `cydir` 加它的闭包：每个文件一个 `cyfile`，超过 32 MiB 的文件是一个 chunk list，chunk 是不超过 32 MiB 的 `mix256`。文件名保留上游的原名（分片 GGUF 靠文件名互相找到）。

**模型自己的元数据写在 PackageMeta 里。** PackageMeta 是 FileObject 的形态，多出来的字段会原样保留并算进对象 id（`cyfs-ndn/src/ndn-lib/src/fileobj.rs:10-24`），所以这些字段被 AppDoc 的 `pkg_objid` 钉住：

```json
"model": {
  "schema": "buckyos.model/1",
  "catalog": { "driver": "qwen", "id": "qwen3.5-4b" },
  "variant": "q4_k_m",
  "format": "gguf",
  "mode": "chat",
  "files": [ { "role": "model", "name": "<file>.gguf" } ],
  "mem_mb": { "base": 3200, "per_1k_ctx": 40 },
  "defaults": { "ctx_size": 16384, "parallel": 1 },
  "license": { "name": "Apache-2.0", "url": "<许可全文的地址>" },
  "upstream": [ { "name": "<file>.gguf", "url": "https://huggingface.co/<org>/<repo>/resolve/<commit>/<file>.gguf", "sha256": "<64 位十六进制>" } ],
  "origin": "上游官方仓库，或社区量化（写明是谁、哪次提交）"
}
```

以上是示意，字段在冻结接口时定。这一段就是这个类型的 payload 清单，带自己的版本号。`catalog` 把它和 AICC 目录里的模型对上；`format` 用来和引擎对；`files` 说明目录里哪个文件是什么角色，至少有 `model` 和 `mmproj`（视觉模型的投影文件）；`upstream` 只是出处记录，节点不访问它。

**模型对整个 Zone 可用。** spec 记在安装它的管理员名下（`users/<管理员>/apps/<AppId>/spec`），但 AICC 是 Zone 级的，装好的模型不按用户隔离。同一个模型 App 被另一个管理员再装一次时（界面上会显示已安装），`local-models` 只用先装的那个实例。

**新类型要补的地方。** 平台里按 App 类型分支的地方很多（清单见 L0-3），每一处都要对 `model` 有明确的行为：

- `AppType` 增加 `model`，按 `doc/pikg/types.md` §6 的门槛登记：
  - 子包键 `model`，形式只有 `dir`；payload 清单是 PackageMeta 的 `model` 段。
  - 大小上限是目标磁盘的剩余空间，在检查阶段报，不走包文件的暂存配额。
  - 内容类别按“在节点上执行代码”算。权重本身不是代码，但它由以 root 运行的第三方引擎解析（Q14），所以按保守的一类算；签名可信时风险等级是中，不影响安装。这是我的取舍。
  - 模型 App 没有 `.pikg` 文件。两份包文件的 reader 遇到 `model` 类型直接拒绝；共用向量里放一组 AppDoc、PackageMeta 和一个小闭包作样例。
  - 检查、提交、升级、卸载用 `web`、`dapp` 那一行的方法（`apps.inspect`、`apps.submit`、`apps.upgrade`、`apps.uninstall`），谁能装照那里的规则。
- 给 `model` 类型开放 `dir` 形式的子包。格式文档把这列为兼容变更（`doc/pikg/format.md:22`）。
- 安装器把它当作“可以部署的 App”；创建 spec 时不自动启动。
- 调度器：`model` 原生运行，不要求容器包、脚本包或 Agent 包（现在缺这些包会报错，§3.2）。
- node_daemon：增加运行时 `Model`（§4.8）。
- 桌面不给模型 App 图标（现在只隐藏 Agent，`frame/desktop/src/app/backend-apps.ts:107`）。应用管理里它照常出现，类型显示为“模型”，可以在那里卸载。

**spec 里新增一个可选的 `model` 段，放可变的运行设置。** AppDoc 和 PackageMeta 是不可变的；引擎、设备、预留量会变，所以另放。这一段由 `local-models` 写：

```json
"model": {
  "content": "cydir:<权重目录的 ObjId>",
  "format": "gguf",
  "files": [ { "role": "model", "name": "<file>.gguf" } ],
  "engine": "llama.cpp",
  "device": "auto",
  "served_name": "qwen3.5-4b",
  "need_mb": 3900,
  "ctx_size": 16384,
  "parallel": 1,
  "api_key": "<随机>",
  "requested_at": 0
}
```

以上是示意。前三项是从 PackageMeta 抄来的，节点启动引擎时直接用，不用再去读 PackageMeta。`served_name` 是这个模型在入口上的名字，装好时定下来，之后不变（§4.11）。`need_mb` 加上 `device` 就是资源申请的内容；`requested_at` 是 `local-models` 把 `state` 置为 `running` 时写的时间，调度器用它排先后。调度器给实例的配置（`AppServiceInstanceConfig`）也增加一个可选的 `model` 段，写分配结果：放在哪些内存池、各预留多少。

**`local-models` 和 node_daemon 之间另外有三个键**，都在 `nodes/<节点>/model_runtime/` 下（名字在冻结接口时定）：

| 键 | 谁写 | 内容 |
| --- | --- | --- |
| `settings` | `local-models` | 这个节点是否启用本地模型、每个引擎选哪个后端、每个内存池最多给本地模型用多少 |
| `status` | node_daemon | 硬件探测的结果：设备、各后端能不能用及原因、选中的引擎构建、每个内存池的容量 |
| `models/<AppId>` | node_daemon | 这个模型在本节点上的情况：实测内存、最近一次启动的结果和原因 |

调度器只读 `status` 里的内存池容量。先例是扩展包：Control Panel 写 `nodes/<节点>/ext_tools_online/<在线项>`，node_daemon 把进度写在 `nodes/<节点>/ext_tools/<包>`。

### 4.4 `local-models` 服务

- **落点。** crate `src/frame/local_models`，服务名 `local-models`，端口 4140，kapi 路径 `/kapi/local-models`。按 HomeStation 的做法以 `KernelServiceSpec` 接入，实例数 1，放进 `system` 角色（M4）。
- **它做的事：**
  - 目录：订阅 config_feed 里的模型 App（§4.6），告诉界面有哪些可以装、每个在这个 Zone 里放不放得下、装了没有。
  - 运行设置：一个模型 App 装好后，给它的 spec 填上 `model` 段的默认值，并定下它在入口上的模型名；之后管理员改引擎、设备、上下文长度都改在这里。
  - 推理入口：校验 key，按模型找到实例，没在运行就提交申请并把请求挂起，就绪后转发；数每个模型的 idle 时间，到点把 spec 置为 `stopped`（§4.9）。
  - 在 AICC 里登记实例 `local`，库存变了就让 AICC 刷新（§4.11）。
- **它不做的事：** 不安装和卸载模型（那是应用安装器的事），不下载权重和引擎，不决定模型放在哪个节点、哪个设备，不记资源账，不起停引擎进程，不探测硬件。
- **怎么知道装了新模型。** 它定期看 system-config 里类型是 `model` 的 App。spec 是安装流水线在内容取完并校验之后才创建的，所以“有 spec”就等于“内容已经在了”。发现一个还没有 `model` 段的，就按 PackageMeta 里的默认值填上，然后让 AICC 刷新库存。
- **配置**放在 system-config 的 `services/local-models/settings`，只由本服务的 RPC 修改，改完立即生效：

  ```json
  {
    "schema": "buckyos.local_models.settings.v1",
    "api_key": "<首次启用时随机生成，AICC 用它访问入口>",
    "defaults": { "idle_exit_secs": 300, "start_deadline_secs": 840, "load_timeout_secs": 600 },
    "models": { "<AppId>": { "idle_exit_secs": 600, "load_policy": "on_demand" } }
  }
  ```

  这里只放入口自己用的设置。和资源有关的设置写在模型 App 的 spec 里，因为调度器和节点要读；每个节点的后端和内存池上限写在那个节点的 `model_runtime/settings` 里。
- **不建数据库，也没有只在内存里的真相。** “装了哪些模型”是 system-config 里类型为 `model` 的 App；“哪个在运行”是它们的 spec 和实例状态。服务重启后从这些键恢复：对正在运行的实例，idle 计时从重启那一刻重新开始。引擎进程由 node_daemon 管，本服务崩溃不会留下没人管的进程。
- **目录。** config_feed 的订阅缓存放在服务的数据目录下（`get_data_folder()`，同 AICC，`frame/aicc/src/service/mod.rs:549`），由 config_feed 自己管。权重和引擎都不在本服务的目录里。

### 4.5 推理引擎

**一个本地模型由两部分组成：权重和推理引擎**（Q2）。两部分分开下载、分开升级，用户可以在我们支持的引擎里给一个模型换引擎。引擎决定三件事：

- **能读哪种权重。** 每个引擎声明自己能读的权重格式（llama.cpp 是 `gguf`）。权重子包的 PackageMeta 写明权重的格式（§4.3），“这份权重能用哪些引擎”由两边对出来，不逐个列引擎。
- **快慢和能用的硬件**，也就是它有哪些后端。
- **用什么协议访问。** 引擎声明自己提供的协议客户端、API 类型和路径（§4.10、§4.11）。

换引擎（`model.set` 的 `engine`）：新引擎读得了已装的权重，就只改 spec 的 `model.engine`，实例退出后下次用新引擎启动；读不了，接口返回需要另装哪个权重模型，由界面引导。这个领域变得很快，所以第一期就把“模型 → 引擎”做成可以改的设置，哪怕真实的引擎只有 llama.cpp 一种：用户现在能换的是它的各个后端构建，换引擎种类的路径用测试引擎验证。

**分发：一个只有在线项的扩展包** `ext-llm`（形态照 `ext-fonts`）。每个引擎构建是一个在线项，`auto: false`，地址直接指向 llama.cpp 的 GitHub Release，钉 SHA256 和字节数。包本身只有几 KB，随系统预装并默认启用；节点上什么都不会自动下载。引擎升级、增加引擎构建都是发 `ext-llm` 的新版本，不用等系统版本。理由：

- 这是 owner 定的“用到才下载”的通用机制（D31），节点侧的下载、校验、原子替换、进度、界面（设置 → 扩展工具）都已经有了。
- 在线项按节点请求下载，正好表达“这台节点用哪个后端”。包的平台选择器只有 `os` / `arch`，不用为“GPU 厂商”加新维度。
- CUDA 运行库由节点从上游取，我们不再分发，适用 `doc/licensing.md:28` 对在线项的处理。
- PIKG 格式已于 12-01 冻结，这个做法不需要改格式。

在线项按平台列出（§3.3 的表就是清单）。CUDA 的引擎包和 `cudart` 运行库是两个归档，做成两个在线项，启动时把运行库目录加进动态库搜索路径。

**引擎写在代码里，不做声明式的引擎描述格式。** “我们支持的引擎”就是代码里有的引擎。每种引擎分两半：

- **引擎说明**，一张静态表，放在 buckyos-api 里，`local-models` 和 node_daemon 都读：能读哪些权重格式；提供哪些协议客户端、API 类型和路径；从请求的哪里读模型名；每个平台有哪些构建、各需要哪些在线项；支持的引擎版本范围。
- **引擎启动器**，在 node_daemon 里，每种引擎一个模块，实现同一个 trait：怎么列设备、怎么拼启动参数和环境变量、怎么判断就绪、怎么停。

引擎种类很少，而启动参数和就绪语义各不相同，先写两个（llama.cpp 和测试引擎）再谈抽象。

**llama.cpp 启动器的要点：**

- 启动：`llama-server --model <路径> [--mmproj <路径>] --host 127.0.0.1 --port <分配的端口> --api-key-file <临时文件> --alias <目录里的模型 id> --ctx-size <N> --parallel <N> --device <设备> --offline --no-ui`，向量和重排模型按 PackageMeta 里的 `mode` 加 `--embedding` / `--rerank`。
- 就绪：`GET /health` 返回 200。加载期间它返回 503，所以不能用“端口能连上”当就绪。
- 停止：先正常终止，10 秒后强杀。
- 日志写到节点的日志目录，按模型分文件、限大小。默认日志级别下不得出现请求正文（验收项）。

**硬件探测在 node_daemon 里做，不依赖 `DeviceInfo`**（它的问题见 §3.2）。节点的 `model_runtime/settings` 存在时才探测，结果写进 `model_runtime/status`。分两级：

1. **不需要引擎的探测。** 读 OS、架构和系统内存；Linux 上读 `/sys/class/drm` 的厂商号和显存；有 `nvidia-smi` 就执行它取驱动版本和显存（执行外部程序，不 `dlopen`，静态 musl 也能用）。据此定候选后端和内存池的初值。自动选择的顺序：NVIDIA → `cuda`（按驱动版本选 12.x 或 13.x 的构建）；Apple Silicon → `metal`；AMD 或 Intel 的 GPU → `vulkan`；都没有 → `cpu`。这一级不下载任何东西，所以“启用本地模型”本身不会让节点去下几百 MB 的引擎。
2. **用引擎验证。** 候选构建下载之后（第一次部署模型时，或管理员在界面上点“检测”时）执行 `llama-server --list-devices`，得到这个后端看到的设备名和显存，同时验证这份二进制在这台机器上能跑。`backend` 是 `auto` 时，候选构建不能用就顺次退到下一个，最后是 `cpu`，每一步的原因都记进 `status`。管理员指定了后端时不退，直接报错。

`status` 里的内存池用和后端无关的名字（`mem`、`gpu0`、`gpu1`……），“内存池对应引擎的哪个设备名”由节点自己记。

**用户选择**（原话“原理上允许用户选择”）有三处：每个模型的引擎（`model.set` 的 `engine`，默认取读得了这份权重的第一个引擎）；每个引擎在某个节点上的后端（`engine.select`，例如 AMD 卡从 `vulkan` 换到 `rocm`，或者强制 `cpu`；AMD 默认 `vulkan`，Q3）；每个模型的设备（`model.set` 的 `device`，默认 `auto`）。

### 4.6 发布、安装与下载

**信任链。** 节点不直接从 Hugging Face 之类的上游下载（Q5、Q10）。从签名到每一个字节：

```text
官方签名的 config_feed 快照 ─> AppDoc ─pkg_objid─> PackageMeta ─content─> cydir ─> 每个文件的 cyfile ─> chunk list ─> 每个 chunk
```

每一步都按对象 id 校验，所以要信任的是签名人和内容，不是下载地址和传输通道。

#### 发布一个权重模型

发布一个权重模型就是发布一个 App（M1）。官方对每个权重模型做一次：

1. **核对上游。** 下载上游文件，核对 SHA256 和许可。只发布许可允许再分发的模型，第一期只收 Apache-2.0 和 MIT。
2. **对象化。** 把权重目录放进下载服务对外提供的目录，由 cyfs-ndn-dir 对象化成一个 `cydir`（`local-link` 模式，文件留在原地，不拷贝）。得到的闭包必须符合 PIKG 的 `dir` 形式；发布前用现成的校验代码走一遍（`kernel/buckyos-api/src/pikg/dir_form.rs`，或 websdk 的 `walkDirClosure`）。这种形式里对象的时间固定为 0，同一份文件在任何机器上得到同一个 `cydir` id。cyfs-ndn-dir 现在还做不出符合要求的闭包，要补的见下面“下载服务”。
3. **做 App 的工件。** 用发布 App 的标准工具 `buckyos pikg`（在 websdk 里）。它要增加 `model` 这个种类：子包的内容不打进包，只按引用给出（`cydir` id、总大小、`source_url`、上面那段 `model` 元数据）；产物是 AppDoc 和 PackageMeta 两个对象，不打 `.pikg`。PackageMeta 也放到下载服务上，`source_url` 指向它。
4. **发布 AppDoc。** 把 AppDoc 和 PackageMeta 作为一个条目放进 config_feed 的 `local-models` 命名空间，官方签名，发到 aimeta（N2、N5）。

重打包不改权重的任何字节，不自己量化（N3）。上游文件的 SHA256 写在 PackageMeta 的 `upstream` 里，任何人都能验证我们发的就是上游那个文件。

**首批**（Q9）：从 `qwen3.5-4b` 开始，它在 CPU 上能跑，DV 用它；再加 `qwen3.5-27b` 和 `qwen3.6-35b-a3b`。上游优先取官方仓库的 GGUF，没有时可以取钉了摘要的社区量化，`origin` 里写明来源。每个模型都要实际核对上游仓库、文件、摘要和许可，核对不了的不发布。界面上“可部署”改为“目录里有这个模型的 App”，不再看 AICC 的 `local_deployable`（这个字段先留着不动）。

#### AppDoc 怎么到达 Zone（P1）

现在没有“把一个 App 发布出去、让别的 Zone 按标识解析到”的路径：没有工具把 AppDoc 写到 BNS 或别的可解析的位置，桌面也没有应用目录（§3.2）。但“按标识安装”的流水线是通的，只差解析这一步能找到 AppDoc。owner 在 P1 里定了载体：现在所有的权重都是官方发布的，和系统支持的模型列表一起，所以放在 aimeta 的配置里更新，安装包里带预装的。具体是：

- config_feed 的 `local-models` 命名空间：源目录 `src/frame/local_models/model_apps/`，带 `feed.layout.json` 和 `feed.lock.json`；一份预装版本编进二进制；线上由官方发布者签名，从 `https://aimeta.buckyos.org` 更新。加一个模型、换一版权重都不用发系统版本。
- 它和 AICC 的模型目录由同一个发布者、在同一次发布里更新：目录里多一个可以本地部署的模型时，同时发布它的模型 App。两者仍然是两个命名空间，AICC 不读这一个。
- 两个使用者各自订阅、各自验签：
  - `local-models` 用它做目录（`catalog.list`）。
  - Control Panel 的安装器用它解析标识：解析一个 App 的 DID 时，如果它在这个命名空间里，就用这里验过签的 AppDoc。本 Zone 自己登记 AppDoc 的做法现在已经有，预装 App 和 Agent 就是这样解析到的（`frame/control_panel/src/app_installer.rs:135-153`）。
- 信任等级。按标识安装时，现在只有解析证据是“已锚定”才算“可信签名”，否则按无签名算（`frame/control_panel/src/app_install_frontdoor.rs:305-323`）。订阅源里的 AppDoc 是信用表里的发布者签过的，登记时给它和“已锚定”同级的证据，安装走普通策略，确认页的“可信的依据”写明是哪个发布者。
- 以后出现非官方发布的权重时，才需要通用的 App 发布路径（§4.13）。

#### 安装

模型页的“部署”就是一次标准的应用安装（§3.1 的流水线）：

1. 界面打开系统的安装对话框，带上这个模型 App 的标识（`/sysdlg/app_installer?identifier=…`）。这就是装别的 App 用的那个对话框。它调 `apps.inspect` 并显示检查结果：要下载多少、磁盘够不够、当前环境有没有资源启动、许可、安全等级和风险等级。
2. 管理员确认（要输密码，和装别的 App 一样）后调 `apps.submit`，不自动启动。安装任务在 TaskMgr 里，托盘和任务中心都能看到进度。
3. 取内容：先取 PackageMeta，再取 `cydir` 的闭包（见下面“下载”）。
4. 校验、提交安装计划；调度器建 spec（`state` 是 `stopped`）。
5. `local-models` 发现新的模型 App，给 spec 填上 `model` 段；调度器把实例绑到一个节点；AICC 的库存里出现这个模型。

卸载是 `apps.uninstall`：停实例、节点清理、spec 置为已删除、释放内容。

安装流水线要改的地方：

- **检查结果。** `apps.inspect` 对 `model` 类型多给三样：总字节数和 cache 分区的剩余空间（不够是阻塞原因）、适配判断（见下，不是阻塞原因）、许可。
- **选包和计划。** 权重子包的内容形式是 `dir`，不是现在写死的“归档”（`frame/control_panel/src/app_install_planner.rs:478-506`）。
- **取内容。** 认 `cydir`；用下面的新接口，带每块的超时、续传和字节进度（现状见 §3.2）。
- **校验和保留。** 校验的是闭包完整；记账和释放要认 `dir` 形式（`frame/control_panel/src/buckets.rs:124-152` 现在把不是 chunk list 的内容都当成单个 chunk）。释放时要删掉文件和 named store 里的 Local Link 记录。
- **任务可以续。** Control Panel 重启后，没完成的安装任务要能接着下，已经下完的块不重取。现有的任务恢复逻辑（`frame/control_panel/src/app_install_runner.rs`）覆盖到哪一步在 L0-3 核对。
- **不等实例运行。** 模型 App 装好时是停止状态，安装的最后一步不能等它运行起来。
- **升级不留旧权重。** 安装器会保留上一个版本的包内容用来回退（`doc/pikg/types.md` §10）。新版本换了权重时，模型 App 不保留旧的那份，也就不支持回退；权重没变的升级不受影响。

#### 资源够不够，安装前告诉用户（M2）

有两处会算这个：`local-models` 的 `catalog.list`（浏览时），和 Control Panel 的 `apps.inspect`（确认安装前）。两处调的是和调度器同一个函数（§4.7），对每个候选节点给出三档之一。估算内存 = `mem_mb.base + per_1k_ctx × ctx`；PackageMeta 没写时用“文件大小 × 1.2 + 1 GB”。

| 档 | 条件 | 界面上的话 |
| --- | --- | --- |
| 放得下 | 估算内存不超过某一块 GPU 的内存池容量 | 可以完全在这块 GPU 上运行 |
| 部分在 CPU | 超过显存池的容量，但不超过它加上系统内存池的容量 | 能运行，速度会慢 |
| 放不下 | 两个池加起来也不够 | 这台设备内存不足，装了也启动不了 |

安装对话框在确认前显示这一档。“放不下”时写明原因并要求再确认一次，不拦（P4）：管理员可能正要调内存池的上限，或者换硬件。

AppDoc 的 `req_capbilities` 第一期不填。安装器现成的能力检查会直接拦住安装，而它用的数来自 `devices/<节点>/info`，显存只有第 0 块 NVIDIA 卡的，AMD 和 Apple 的机器上是错的（§3.2）。

#### 下载

**可续传的下载加在 `CyfsNdnClient` 里**（N7）。在 cyfs-ndn 的 `ndn-toolkit` 里增加“把一个 `cydir` 取到本地目录，登记 Local Link，可以续传”的接口（名字实施时定）。行为：

1. 取 `cydir`，按 id 校验；取其中每个 `cyfile` 和它的 chunk list，逐个校验。取对象的 JSON 一律带 `resp=raw`：cyfs-ndn-dir 对不带这个参数的 `cyfile` 和 chunk list 请求返回的是文件内容，不是对象。
2. 每个文件写到目标目录下的 `<文件名>.part`，先按最终大小预分配。逐块取：每块一个请求，整块读进内存，按 chunk id 校验，通过后写到它自己的偏移处并落盘，再在旁边的进度文件里记下这块已完成。默认 4 块并行。
3. **续传就是跳过已完成的块**（Q4）。再次调用时读进度文件接着取；没取完的那一块重新取，最多重下 32 MiB。进度文件对不上（目标换了、文件大小不对）就从头来。
4. 一个文件的块全部完成后，按 chunk list 把整个文件再校验一遍，通过才改名成正式的文件名。
5. 所有文件就位后，**一次性**为每个 chunk 登记 Local Link，把 `cyfile`、chunk list、`cydir` 对象存进 named store，并 pin 住 `cydir`。Local Link 只能在文件完整之后登记，原因见 §3.2。
6. 调用方可以给每块设超时、取消、拿到按字节的进度。

要求：

- 现有接口的行为不变，新接口带自己的测试。现在没有任何测试覆盖 `pull_to_local_file*`，这次一并补上。
- 每块的超时建议 1800 秒（现在整个请求只有 30 秒）。失败的块按 30 秒到 30 分钟退避重试。
- 请求不带本 Zone 的任何凭据；代理只认环境变量。
- 它的 future 不是 `Send`，调用方要放在单线程的 LocalSet 上跑（`frame/control_panel/src/ndn_download.rs:26-84` 已经是这样）。
- **跨仓库的顺序。** buckyos 依赖 cyfs-ndn 和 websdk 的 `main` 分支。开发期间用本地的 `[patch]` 指向本机的 cyfs-ndn，不提交这段 patch；cyfs-ndn 的改动合进它的 `main` 之后，buckyos 再 `cargo update`。websdk 也要先推。往这两个仓库的 `main` 推送是对外的动作，要 owner 确认。

**下载发生在安装流水线的取内容阶段**（P2），和别的 App 一样。owner 的说明：named store 是 Zone 级的，下载完成就说明内容在 named store 里了；node_daemon 启动别的 App 时也是通过 named store 拿包（`kernel/node_daemon/src/app_loader.rs:1242-1264`）。所以安装器和节点之间不需要另外传“下载好了没有”，节点只问 named store（§4.8）。beta 2.2 只有一个节点（M6），下载和运行在同一台机器上。

**权重落在哪**（N8）。`$BUCKYOS_ROOT/data/cache/local-models/weights/<cydir 的十六进制 id>/`，保留上游的原文件名。

- 它必须是文件系统上的普通文件，因为引擎按路径打开并做内存映射。
- 它可以重新下载，所以放 cache 分区。按 `doc/path_usage.md` 的要求，这条理由写进持久数据格式的文档。
- 目录按内容的 id 命名：App 升了版本而权重没变时，不会再下一遍。
- 它同时以 Local Link 登记在节点的 named store 里，不占第二份磁盘。这是 owner 说的分布式方向的基础：以后节点之间可以按 chunk 传权重，或者让引擎直接从 named store 读（§4.13）。

#### 下载服务（M7）

下载服务是一个 cyfs-ndn-dir。客户端依赖的就是它现有的按 id 取的接口（`cyfs-ndn/src/ndn-toolkit/src/cyfs_ndn_dir_server.rs:292-306、397-555`）：

- `GET <前缀>/<chunk id>` 返回这个 chunk 的字节。
- `GET <前缀>/<对象 id>?resp=raw` 返回对象的 JSON。
- 对象 id 写成 `类型:十六进制`。客户端自己按 id 校验，不依赖响应头。

子包的 `source_url` 是 `<前缀>/<PackageMeta 的 id>`。安装器取到 PackageMeta 以后，把地址里的 id 换成 `content` 的 id 再取（`frame/control_panel/src/ndn_download.rs:263-299`），所以一个模型 App 的所有对象和 chunk 都在同一个前缀下。

对照现在的代码，它还差四件事（P3）：

1. **大文件要切成 chunk list。** 扫描器现在把每个文件整个算成一个 `mix256` chunk（`cyfs_ndn_dir_server.rs:982-984、1180-1182`）。二十几 GB 的一个 chunk 没法分块校验，没法续传，客户端也不可能整块读进内存。要改成超过 32 MiB 的文件按 32 MiB 切，FileObject 的 `content` 是 chunk list，每个 chunk 以“原文件的一段”登记 Local Link（`ChunkLocalInfo` 已经有 `range` 字段）。
2. **目录里的 FileObject 要能按 id 取到。** 带 `dirobj.meta` 的目录对象化时，文件的 FileObject 只内嵌在目录对象里，没有单独存进 store（`cyfs_ndn_dir_server.rs:1169-1193`），chunk list 对象也要存。
3. **对象化的结果要符合 PIKG 的 `dir` 形式。** 子项按对象 id 引用，目录对象不带 `meta`，对象里的时间是 0（`doc/pikg/format.md` §2.1）。两边的对象是按同一套定义做的，但逐字节一致要实测。
4. **任意对象要能按 id 取到。** PackageMeta 不是文件。现在手工放一个 `.cyobj` 只能按路径取到它（`cyfs-ndn/doc/ndn_dir_router 需求.md` 末尾），扫描器不会把它存进 store。

Range 请求它只认起点，本单按整块取，用不到。

这四件事在本单的 L3 里做，和客户端的改动一起提给 cyfs-ndn（P3：用真实需求完善 cyfs-ndn-dir）。开发和测试用本机起的 cyfs-ndn-dir，不等官方的。

### 4.7 调度：资源申请与分配

**流程**（Q1、N1）。每次加载都经过平台调度器，分成两步：

- **资源申请**：`local-models` 把模型 App 的 spec 置为 `running`，同时写 `model.requested_at`。要多少资源写在 spec 的 `model` 段里。
- **资源分配**：调度器在自己的下一轮里查实例所在节点的预留账。放得下，就把实例从挂起改成运行，节点配置里这个实例的目标状态变成运行；放不下，实例保持挂起，申请留在那里，以后每一轮再看。
- **释放**：`local-models` 把 spec 置回 `stopped`。调度器把实例置为挂起，它的预留从账上去掉。

这条“改 spec 的 `state` → 调度器改实例状态 → node_daemon 起停”的路是 App 现有的（§3.1）。idle 退出本来就是一种由调度控制的资源切换（M3），所以它也走这条路。本单在调度器里补的是下面这些。

**1. 输入。**

- 节点的内存池：读 `nodes/<节点>/model_runtime/status`，每个池一个容量。容量 = 这个池的总量减去留给系统的余量（默认值实施时按实测定，写进文档），再和管理员设的上限取小。它是静态的，只在硬件或设置变了的时候变。放进 `NodeItem.resources`（这张表已经有，目前没人用）。
- 模型 App 的需求：读 spec 的 `model` 段（`need_mb`、`device`、`requested_at`）。判断 spec 有没有变时要把这一段算进去；现在连 GPU 字段都不比较（§3.2）。
- 不读任何实时占用。

**2. 绑定：选节点和设备，看容量，不看当下有没有空**（M6）。spec 有了 `model` 段就绑定，不等它第一次运行。

- 候选节点：能放实例、启用了本地模型（有 `status`，没有被管理员在 `settings` 里关掉）的节点。调度器在其中选一个放得下的；有多个时，先选能完全放进 GPU 的。安装时指定的目标节点不参与这个选择，现在对所有 App 都是这样（§3.2）。
- 在一个节点上怎么放：`device` 是 `auto` 时按“完全放进一块 GPU → 部分在 CPU → 纯 CPU”的顺序，用内存池的容量判断，取第一个放得下的。指定了设备就只看那个设备。这样大模型不会因为 GPU 暂时被占就落到 CPU 上。
- 预留量：完全在 GPU 上，在那块 GPU 的池里预留 `need_mb`；纯 CPU，在系统内存池里预留 `need_mb`；部分在 CPU，占满那块 GPU 的池，余下的记在系统内存池。Apple Silicon 的 GPU 和各种核显用的就是系统内存，它们没有自己的池，只记系统内存池，不能记两遍。
- 结果写在实例的配置里（放在哪些池、各预留多少）。实例初始是挂起状态。
- 哪儿都放不下：不建实例，这一轮照常继续。现在的调度器遇到放不下的 spec 会让整轮作废并一直重试，把别的调度也挡住（§3.2）；对模型 App 要改成跳过。
- 重新绑定：`need_mb`、`device` 或内存池容量变了，使现在的放法按容量不再成立时，重新选一次。只在实例挂起时做，不搬正在运行的实例。
- 多节点时，节点要能从 Zone 的 named store 拿到不在本机的权重（P2）。这一段现在没有，是第二期的事（§4.13）。

**3. 激活：查账。** spec 是 `running`、实例是挂起时：

- 账 = 这个节点上所有运行中的模型实例的预留之和，按池分开。
- 这个实例要用的每个池里“已预留 + 本次预留 ≤ 容量”，就激活；否则保持挂起。现在的代码把挂起的实例恢复运行时不做任何检查（§3.2），这一步是新增的。
- **先来先得。** 同一个池上有多个申请在等时，按 `requested_at` 的先后；排在前面的没激活，后面要用同一个池的也不激活，即使它小、放得下。互不相干的池互不影响。
- **不抢占**（Q7）。调度器不会为了激活一个申请去挂起另一个运行中的实例。能让实例提前退出的只有管理员的 `model.unload`。

**4. 和别的 App 的关系**（M2）。预留账只管模型 App。别的 App 和服务的放置、起停照旧，它们的内存也不进这本账；模型能用多少由内存池的余量和管理员设的上限来留。

**5. 同一套算术两处用。** “某个节点按容量放不放得下”“现在激活的话账上够不够”“最早什么时候够”这三个判断，`local-models` 也要用：安装前的适配判断，以及入口决定是排队还是立即返回错误（§4.9）。把它写成 buckyos-api 里的一个纯函数，输入是内存池、各模型 App 的 `model` 段和实例状态，调度器和 `local-models` 调同一个函数，避免两边算出不同的结果。

**没改的：** 调度器 5 秒一轮的节奏；只有 OOD 和 Server 节点能放实例。

**代价**（M3，已接受）。从入口提交申请到引擎进程开始启动，要等调度器的一轮和 node_daemon 的一轮，最多约 10 秒，平均约 5 秒，然后才是模型自己的加载时间。idle 退出也一样：账在调度器的下一轮就释放了，进程要再过一轮 node_daemon 才真正退出。

### 4.8 节点上的执行

node_daemon 增加一种运行时 `Model`，实现现有的 `RunItemControl`（部署、启动、停止、查状态；`kernel/node_daemon/src/run_item.rs:22-52`）。进程管理沿用 `native_app.rs`。它不经过 package-lib：package-lib 只会把包当 tar.gz 解开（§3.2），而权重已经是放好的文件。

- **部署。** 做两件事：确保这个模型的引擎构建已经在本机（没有就请求 `ext-llm` 的在线项，并做 §4.5 的第二级探测）；从 named store 拿权重，和 node_daemon 给别的 App 装包是同一个思路（P2）：向 named store 核对 `model.content` 这个 `cydir` 是否完整，文件在哪里取自 chunk 的 Local Link 记录（`cyfs-ndn/src/named_store/src/ndm.rs:652、872`），不靠安装器和节点约定目录。named store 里没有时报部署失败并写明原因；节点不去下载服务取。引擎的在线项可能要下几百 MB，所以部署在后台任务里做，部署函数立即返回，状态报“部署中”；node_daemon 一轮里要等所有实例的检查都结束（§3.2），不能让它卡住别的实例。目标状态是停止时也要部署；现有的 `ensure_run_item_state` 在这种情况下会不会部署，在 L0-4 核对。
- **启动。** 按实例配置里的分配选设备，按 spec 的 `model` 段拼参数，端口用调度器给这个 App 分配的端口，key 写进一个只有本用户可读的临时文件。启动函数不等模型加载完。
- **就绪。** 用引擎启动器的就绪判断（llama.cpp 是 `/health` 返回 200），不用“端口能连上”。加载中报“启动中”，不报“已启动”。
- **先停后起。** 同一轮里，一个节点上要停的模型实例先停完，再起要起的。调度器会在同一轮里释放一个实例、激活另一个，两个变化同时到达节点；如果先起后停，两个模型会短暂地同时占着显存。
- **启动失败和崩溃。** 结果和原因写进 `model_runtime/models/<AppId>`。启动失败后不自己反复重启，由入口决定：入口把 spec 置回 `stopped`，资源随之释放（§4.9）。运行中崩溃的，目标状态还是运行，按 `native_app.rs` 现有的退避重启。
- **实测内存。** 实例第一次就绪后，量一次它实际占了多少（就绪前后内存池可用量的差，以及进程的常驻内存），写进 `model_runtime/models/<AppId>`。`local-models` 读到后更新 spec 的 `need_mb`，以后的申请就用实测值。
- **留给引擎的余地。** llama.cpp 的 `--fit` 决定多少层放进显存。调度器只管“这个池里总量够不够”。
- **进程不残留。** 引擎进程由 node_daemon 按 `local/app_native/` 下的记录管理，node_daemon 重启后接管，不重复起。Windows 上用 Job Object，Linux 上用进程组加父进程退出信号；现有的 `native_app.rs` 做到了哪一步在 L0-4 核对。
- **卸载。** 停进程，删掉 `model_runtime/models/<AppId>`。权重文件和 named store 里的记录由安装器释放内容时删（§4.6）。引擎构建不删，它属于扩展包。
- **权限。** 引擎进程以 node_daemon 的身份运行，Linux 上是 root（Q14）。

### 4.9 按需加载、idle 退出与时间预算

这一节都在 `local-models` 的入口里。

**一个模型在入口眼里的状态**，由 spec、实例配置和节点上报拼出来：`stopped`（spec 是 `stopped`）→ `waiting`（spec 是 `running`，调度器还没激活）→ `starting`（已激活，引擎没就绪）→ `ready`（没有在途请求）⇄ `busy`（有在途请求）→ `stopping` → `stopped`。启动失败带原因进入 `failed`，下一次成功启动时清除。

**一个请求的处理：**

1. 校验 key，读出请求里的 `model`（JSON 体里的字段；multipart 请求读同名表单项），找到对应的已安装模型。没装返回 `model_not_installed`。
2. 是 `ready` 或 `busy`：在途数没到 `parallel` 就直接转发，到了就等空位。
3. 是 `stopped`：先用 §4.7 的函数估一下等不等得到（见下），等得到就提交申请，请求挂起。期间到来的同一模型的请求挂在同一条申请上，不重复提交。
4. 是 `waiting` 或 `starting`：挂在已有的申请上。
5. 是 `stopping`：等它停完，按 `stopped` 处理。
6. 入口每秒看一次实例的配置。目标状态变成运行，说明已经分配；之后直接探引擎的就绪地址，就绪后转发，不再等节点的下一次上报。
7. 转发时把 key 换成这个引擎自己的，路径和请求体不动，响应体原样流回。
8. 调用方断开：还在 `waiting`、又没有别的请求在等这个模型，就把 spec 置回 `stopped`，撤回申请；已经在 `starting` 的不取消，下次请求可以直接用上。

beta 2.2 只有一个节点（M6），实例和 `local-models` 在同一个节点上，入口直接连 `127.0.0.1:<这个 App 的端口>`。多节点时入口怎么连到别的节点上的引擎，放第二期（§4.13）。

**资源不够时的规则**（Q7、N6）：

- 占着内存池的每个实例都有一个“最早让出时间”：常驻的是永不；空闲的是“最后一次使用的时间 + 它的 idle 时间”；正在处理请求或正在加载的，不早于“现在 + 它的 idle 时间”。这些只有入口知道，所以“等不等得到”由入口估。
- 永远放不下（模型比内存池的容量还大，或者剩下的都被常驻的模型占着）：立即返回 `insufficient_memory`，不提交申请。
- 最早放得下的时间超出这个请求剩余的时间预算：立即返回 `resource_busy`，带 `Retry-After`，消息里写明是哪些模型占着、预计多久以后让出。不让请求白等十几分钟。
- 其余情况提交申请并等。
- 已加载的模型在别人排队期间照常服务自己的请求，这会让它的 idle 计时清零。所以一个被连续使用的模型会一直占着设备，等它的申请最后以 `resource_busy` 结束。这是“不反复切换”的直接结果，第一期接受。

**idle 退出**（Q6）：

- 每个模型一个计时器。在途数从 1 变成 0 时开始计时，有新请求就清零。到了 `idle_exit_secs`，入口把 spec 置为 `stopped`。
- idle 退出是一次由调度控制的资源切换（M3）：入口只提出“这个模型可以停了”，预留由调度器释放，进程由节点停。计时放在入口里，因为只有入口看得到请求（P5）。
- `idle_exit_secs` 同时是这个模型的最短保留时间。最小 60，`model.set` 收到更小的值直接拒绝，不悄悄改成 60。默认 300。
- `load_policy` 有两个值。`on_demand` 是默认：有请求才加载。`keep_loaded`：装好后入口就提交申请，不做 idle 退出。
- `model.load` / `model.unload` 让管理员手动加载或立即退出。手动加载同样要经过调度器，放不下就按规则等。
- owner 的补充：idle 该多长，取决于资源池有多宽松；完全宽松时可以不退出，用内存换首次响应的速度。第一期仍然到点就退出，因为节点上的显存和内存不只给本地模型用，桌面 PC 上尤其如此。以后改成“到点以后，有申请在等才退出”只是入口里换一条规则（§4.13）。

**时间预算。** AICC 实例的 `timeout_ms`、网关的响应超时、`get_aicc_client()` 的超时都是 900 秒。入口必须早于 900 秒返回一个说得清原因的错误，不让上游超时：

- 一个请求“等资源 + 等调度和节点各一轮 + 等加载 + 等空位”合计最多 `start_deadline_secs`（默认 840 秒）。到点时还在 `waiting` 返回 `resource_busy`；已经在 `starting` 返回 `model_load_timeout`，加载继续。
- 一次加载最多 `load_timeout_secs`（默认 600 秒），从实例被激活算起。超过就判定这次启动失败：入口把 spec 置回 `stopped`，返回 `engine_failed`。
- 启动失败后，入口对这个模型做退避（30 秒起，逐次加倍，最长 10 分钟），退避期内的请求直接返回 `engine_failed` 和上次的原因，不反复提交申请。

### 4.10 对外接口

**安装和卸载不在这里。** 它们是 Control Panel 现成的 `apps.inspect`、`apps.submit`、`apps.uninstall`，界面直接调（§4.6）。

**推理入口**，路径前缀 `/kapi/local-models/v1`，Bearer 鉴权。入口是一个按模型分发的转发器，不翻译协议：用什么协议访问一个模型，由它的引擎决定（Q2）。

- `GET /models`：入口自己回答，列出已安装的全部模型，不管加载没有。每个模型的 `id` 是它的模型名（§4.11，通常就是目录里的模型 id），另带目录身份、当前的引擎、这个引擎提供的协议客户端和 API 类型、不支持的特性（供 AICC 的发现使用，见 §4.11）。
- 其余路径：引擎说明里写着这个引擎提供哪些路径、从请求的哪里读模型名。入口按模型找到实例，路径和请求体原样转过去。模型当前的引擎不提供这个路径时返回 404 `unsupported_endpoint`。
- llama.cpp 提供 `POST /chat/completions`、`POST /embeddings`、`POST /rerank`。
- 请求体上限 64 MiB。

**管理接口**是 `POST /kapi/local-models` 上的 kRPC，用 BuckyOS 会话鉴权：

| 方法 | 谁能调 | 作用 |
| --- | --- | --- |
| `hardware.get` | 管理员 | 某个节点的设备、显存、驱动版本、内存池容量；各后端能不能用及原因；当前选了哪个。读的是节点的 `status` |
| `engine.list` / `engine.select` | 管理员 | 某个节点上能用的引擎、每个引擎的各个构建及下载状态；给某个引擎选后端（`auto` 或指定一个）；让节点重新检测 |
| `device.set` | 管理员 | 某个节点的一个内存池最多给本地模型用多少 |
| `catalog.list` | 管理员 | 可以安装的模型 App：App 的标识、对应的目录模型和量化档、要占的磁盘、许可、能跑它的引擎、每个节点上的适配判断（§4.6 的三档）、装了没有 |
| `model.list` | 登录用户 | 已安装的模型：引擎、所在节点和设备、状态、预留量、最近使用时间、设置；在等资源的还带“在等谁、预计多久” |
| `model.set` | 管理员 | `engine`（换引擎）、`idle_exit_secs`（≥ 60）、`load_policy`、`device`、`ctx_size`、`parallel` |
| `model.load` / `model.unload` | 管理员 | 立即提交申请；立即退出 |

**错误**用 OpenAI 的错误体 `{"error":{"code","message","type"}}`。消息里可以有模型名、设备名、数字，不能有请求正文。

| HTTP | `code` | 什么时候 |
| --- | --- | --- |
| 401 | `invalid_api_key` | key 不对 |
| 404 | `model_not_installed` | 这个模型没装 |
| 404 | `unsupported_endpoint` | 模型当前的引擎不提供这个路径 |
| 503 | `resource_busy` | 内存池被别的模型占着，在时间预算内等不到。带 `Retry-After`，消息写明谁占着、预计多久让出 |
| 503 | `insufficient_memory` | 永远放不下：模型比内存池的容量大，或者剩下的都被常驻的模型占着 |
| 503 | `model_load_timeout` | 时间预算用完时模型还在加载。加载继续进行，稍后重试可能成功 |
| 502 | `engine_failed` | 引擎起不来、加载超过 `load_timeout_secs`，或中途崩溃。消息带节点报的原因 |

### 4.11 接入 AICC

- **Known Provider** `buckyos-local`：`local_inference`，默认 `base_url` 是 `http://127.0.0.1:3180/kapi/local-models/v1`。它的协议客户端清单就是“我们支持的引擎用到的协议客户端”：第一期默认 `openai-chat-completions`，另挂 `openai-embeddings`；以后每接一个用别的协议的引擎，就在这里加一个（Known Provider 的一个默认客户端加若干 `extra_protocol_adapters`，`frame/aicc/src/catalog/schema.rs:1034`）。配套一份 Provider Rules。改 metadata 后要更新三组快照、两份生成文档，并跑 `config-feed lock`。
- **AICC 一侧是一个实例 `local`**（M8）。不管 Zone 里有几个模型 App、分布在几个节点上，AICC 只看到一个 Provider，它的 `/models` 列出全部已安装的模型。这里的 local 指 Zone 的本地网络，不是“和 AICC 在同一台机器上”：`local_inference` 的含义是数据不出 Zone，多节点时请求会经 Zone 内的网关到另一个节点。
- **模型标识。** 入口上的模型名在模型装好时定下来，写在 spec 的 `model.served_name` 里，之后不变。一个目录模型装的第一档直接用目录里的模型 id（例如 `qwen3.5-4b`），精确模型名是 `qwen3.5-4b@local`。界面上一个目录模型只让装一档（P6），所以用户看到的都是这种名字。底层不拦第二档：它的名字是“目录 id 加量化档”（例如 `qwen3.5-4b-q8_0`），发现结果里带同一个目录身份；AICC 遇到同一个实例下两个模型对到同一个目录模型时怎样表现，在 L0-1 核对。引擎不进标识，所以换引擎不改变精确模型名，用途表里已经选好的模型不用重选。
- **引擎决定协议，在 AICC 一侧是“模型名对应协议客户端”**（owner 2026-11-27 对 Provider 的第 3 条要求）。入口的 `/models` 给每个模型带上当前引擎的协议客户端。第一期只有 llama.cpp，实例的默认客户端就够用，AICC 不用改。出现“同一种 API 类型、不同协议”的第二个引擎时，才需要让发现结果为单个模型指定协议客户端；现在的 `DiscoveredModel` 没有这个字段，只能在 Provider Rules 里按规则指定（`frame/aicc/src/protocol/binding.rs:117-126`）。先在 L0-1 里把现状核对清楚。
- **实例由 `local-models` 自己登记。** 第一次启用时：生成 key、写进自己的设置、调 `provider.add` 加实例 `local`（`timeout_ms: 900000`）。已存在就不动。登记只在“实例不存在”时做，因为每次 `provider.add` 都会让 AICC 重新探测全部实例。
- **库存刷新。** `local-models` 发现模型 App 装上或卸掉以后调 `provider.refresh_models`。入口常驻，且 `/models` 列的是已安装而不是已加载的模型，所以实例退出不会让 AICC 的库存变空。
- **本地实例的能力和云端的同名模型不一样。** 目录里 `qwen3.5-27b` 写的是 262144 的上下文和 `web_search: true`，本地实例的上下文是配置的 `ctx_size`，也没有联网搜索。不支持的特性由发现结果带上（`DiscoveredModel.unsupported_features`）；上下文长度怎么覆盖要先核对（L0-1）。Qwen 的思考开关在 `llama-server` 上对应什么请求参数，写进 Provider Rules（L0-2）。
- **AICC 侧只修两处通用问题，不加本地专用逻辑：**
  1. 启动时发现失败、又没有“上次可用库存”的实例，现在要等下一次设置重建才恢复。改成定时重试也覆盖它们。
  2. Provider 返回 OpenAI 错误体时，把 `code` 和 `message` 带进 AICC 的错误，并带上实例名。现在只有一句 `provider_error: HTTP request failed`。
- **空库存。** 如果 `provider.add` 不接受空库存（L0-1），就改成第一个模型装好时才登记，不为此改 AICC。
- **价格不做特殊处理**（Q8）。`local` 和别的 Provider 实例一样：管理员在价格页给它配价格，可以是 0，也可以让本地模型同样扣 credit；没配价格时，受策略限制的账号按现有规则被拒绝。`local-models` 不替管理员写任何价格项。
- **个人音色。** `voice.rs` 把音色绑定在“实例名 + 精确模型 + 模型版本 + `base_url` 的主机端口”上。换成本单的实例后这四项都稳定。

### 4.12 界面（Desktop → AI Center → 模型页）

- **部署。** 模型详情的“本地部署”区列出这个目录模型的各个量化档，每个是一个模型 App（M5）。每行有大小、适配判断（§4.6 的三档）和许可，放得下的最大一档排在最前。点“部署”打开系统的安装对话框，和装别的 App 是同一个。
- **安装对话框为 `model` 类型多显示的内容：** 要下载多少、磁盘剩多少；当前环境没有资源启动时写明原因（M2、P4）；许可的名称和链接。确认后进度在卡片、托盘和任务中心里，可以取消。引擎和后端不在安装时选，默认自动，装好后在列表里改。
- **界面上同一个目录模型只让装一个量化档**（P6）。已经装了一档时，别的档的“部署”换成提示：先卸载已装的那一档。这只是界面上的限制，底层不拦（§4.11）。
- **本地模型列表。** 每个已安装的模型一行：状态（下载中、未加载、等待资源、加载中、就绪、使用中、出错及原因）、引擎、所在设备、预留的内存、最近使用时间。等待资源时写明在等哪个模型、预计多久。操作：换引擎、idle 退出时间（分钟，最小 1）、是否常驻、立即加载、立即退出、删除（确认时写明会释放多少磁盘）。删除就是卸载这个 App。
- **硬件与引擎。** 一块小面板：识别到的设备和显存、每个内存池最多给本地模型用多少（可改）、能用的引擎、每个引擎当前的后端和各构建的下载状态。后端不可用时写明原因和怎么办，例如“没有找到 NVIDIA 驱动”。
- 文案进现有的全部语言文件。按手机宽度验收：管理员用手机发起部署是正常流程，下载发生在节点上。
- 模型页的 `local` / `deployable` 筛选和徽标沿用，数据来源改为 `local-models` 的 `catalog.list` 和 `model.list`。`local-models` 服务不在时，“部署”保持禁用并说明原因。
- **别处怎么显示模型 App。** 桌面不给它图标。应用管理里它照常出现，类型显示为“模型”，可以卸载，没有“打开”。

### 4.13 第二期

动手前各自另出设计。

**多节点。** 目标是 S4：AICC 所在的节点没有 GPU，模型在另一台节点上跑。调度这一侧第一期已经是按节点做的（M6），第二期要补的是：

1. **节点从 Zone 的 named store 拿不在本机的权重**（P2）。named store 是 Zone 级的，但现在节点只读得到本机的那一份（§3.2），这对所有 App 都一样。权重已经以 Local Link 登记在下载它的那个节点上，节点之间取 chunk 可以走 `/ndm/proxy/v1`（`frame/nfs_server/src/server.rs:84-87`）；引擎要按路径打开文件，所以节点要把内容取到本机的 cache 分区，用的还是 §4.6 的那个接口，只是源换成 Zone 内的节点。
2. **带独显的桌面机多半是 Desktop 类型的节点**，现在不参与放置（`kernel/scheduler/src/scheduler.rs:1175-1177`）。
3. **入口到别的节点上的引擎怎么连。** Agent 已经有 `/kapi/<agent_id>` 经网关转到实例所在节点的做法（`kernel/scheduler/src/system_config_agent.rs:1316-1330`），模型 App 可以照做，引擎用 `--api-prefix` 配合路径。
4. **界面按节点展示硬件和模型。**

带设备侧状态的引擎（个人音色）固定在一个节点，不迁移。（第二期见 `local-model-phase2-todo.md` §4.12.1。）

**通用的 App 发布路径**（M1）。把 AppDoc 发布到别的 Zone 能按标识解析到的地方，对所有 App 都缺（§3.2）。官方发布的权重不需要它（P1）；要支持别人发布的权重时才需要。（第二期见 `local-model-phase2-todo.md` §4.12.1。）

**界面上放开同一个模型的多个量化档**（P6）。底层第一期就不拦，到时要定的是模型页和用途表里怎么呈现两个“同一个模型”。（第二期见 `local-model-phase2-todo.md` §4.12.1。）

**按硬件选子包**（M5）。只为适配硬件的权重变体放进同一个 App 的不同子包。子包的选择条件现在只有 OS 和架构，要加硬件这一维。（第二期见 `local-model-phase2-todo.md` §4.12.1。）

**引擎直接从 named store 读权重**（N8 的后半句）。权重已经是 named store 里的对象，以后分布式的 named store 可以让引擎不依赖“本机有一份完整文件”。这要看引擎能不能从文件以外的地方读权重，llama.cpp 现在按路径做内存映射。（第二期见 `local-model-phase2-todo.md` §4.12.1。）

**第二个引擎：TTS**（Q11）。方向是同样的“推理引擎 + 权重”：找一个能跑 TTS 权重的通用引擎，权重照 §4.6 发布成模型 App，尽量不做只服务一个模型的打包服务。`feature/qwen3-tts-server` 分支上的 `src/tools/qwen3_tts_server/` 是“一个 Python 服务包住一个模型库”，按这个方向它是候选之一，不是既定方案。到时要一起定的有：选哪个引擎，Python 引擎怎么打包分发，音色特征这类设备侧的用户数据放哪（不能放 cache 分区），以及 §4.11 里“模型名对应协议客户端”要不要落到发现结果里。（第二期见 `local-model-phase2-todo.md` §4.12.1。）

**回收策略随资源池变**（Q6）。资源池宽松时延长保留时间甚至不退出，用内存换首次响应的速度；紧张时才按 `idle_exit_secs` 回收。（第二期见 `local-model-phase2-todo.md` §4.12.1。）

**立即调度**（M3）。如果冷启动多等的几秒在实际使用里成了问题，给调度器和 node_daemon 加一个“现在就跑一轮”的入口。（第二期见 `local-model-phase2-todo.md` §4.12.1。）

**安装前的能力检查用对的数**（P4）。把 AppDoc 的 `req_capbilities` 和节点的内存池接起来，让标准的安装检查也能判断一个模型放不放得下。（第二期见 `local-model-phase2-todo.md` §4.12.1。）

### 4.14 安全、隐私、许可

- 入口和引擎进程都只监听 `127.0.0.1`。跨节点的流量走网关的 RTCP。入口自己校验 key，因为网关的 `permit_check` 只限制 App 调用者。
- 每个模型 App 有自己的引擎 key，由 `local-models` 生成，写在 spec 的 `model` 段里，节点启动引擎时落成临时文件。它的作用是让本机的其它进程不能绕过入口直接用引擎（绕过会让 idle 计时和并发数失真）。能读这个 spec 的身份就能读到它，记在 §9。
- 模型 App 不申请任何权限，不挂载用户数据，不对外暴露主机名。
- 引擎启动时带 `--offline`。DV 用 `strace` 确认推理期间引擎进程没有非回环连接。
- 日志、任务记录、错误消息、system-config 里的状态键都不出现请求正文。
- 引擎包作为在线项由节点从上游取；仍要在扩展包的来源记录里写明上游、版本、许可。
- 权重由我们再分发，所以只发布许可允许再分发的模型，第一期只收 Apache-2.0 和 MIT。许可的名称、全文地址和上游出处写在权重子包的 PackageMeta 里，部署前在界面上显示；发布前逐个核对上游仓库的许可。
- 模型 App 的 AppDoc 的信任来自 config_feed 的信用表（领域 `local-models`，没有单独配置时取 `*`）。这个命名空间不设本地层，管理员不能手工加一个没签名的模型 App；开发和测试用 config_feed 的本机测试文件，自己签名、自己起源（`doc/arch/config_feed.md` §9）。
- 安装走标准的流水线，安装策略、批准和审计都是 App 现成的。
- 下载权重的请求不带本 Zone 的任何凭据。
- 第一期不做的隔离记在 §9。

## 5. 与其它 TODO 的关系

- [调度器](../doc/arch/04_scheduler.md)：本单给它加了“按预留记账”和“激活前查账”，只对模型 App 生效。文档要补这一段。
- 应用安装（[App 安装协议](../doc/App%20安装协议.md)、Control Panel 的安装器）：模型 App 走标准的安装流水线。安装器要学会三件事：认 `model` 类型，取和校验 `dir` 形式的内容，按 config_feed 里的 AppDoc 解析标识（§4.6）。
- [PIKG 格式](../doc/pikg/format.md)、[类型登记](../doc/pikg/types.md)：新增类型 `model`；给它开放 `dir` 形式的子包。两处都是格式文档允许的兼容变更，不动已冻结的部分。模型 App 不产出 `.pikg` 文件。
- websdk 仓库：发布 App 的工具 `buckyos pikg` 增加 `model` 种类（§4.6）。
- cyfs-ndn 仓库：`CyfsNdnClient` 增加可续传的 `cydir` 下载；cyfs-ndn-dir 补四处（§4.6）。应用安装和消息附件以后也用得上前者。
- [配置订阅](aicc-config-subscription-todo.md)：模型 App 的 AppDoc 是 config_feed 的第二类内容，新增命名空间 `local-models`，使用者是 `local-models` 和 Control Panel；不改 config_feed 本身。官方源上要多发布一个命名空间，发布流程照 `doc/arch/config_feed.md` §8。
- [扩展包跨平台](opendan-exttools-cross-platform-todo.md)：引擎分发复用它的在线项；本单不改扩展包的格式和安装引擎。
- [自定义 Provider 自动探测](done/aicc-custom-provider-auto-probe-todo.md)：用户自己装的 Ollama、LM Studio、vLLM 仍然走自定义 Provider。本单管的是系统自己装、自己起停的模型。
- [个人音色](aicc-audio-tts-personal-voice-todo.md)：它留下的“打包、谁来启动、API Key 怎么分发”由本单的第二期承接（§4.13）；“本地模型没有价格项”按 Q8 不特殊处理，由管理员在价格页配；DV 发现的第 1、2 条由 §4.11 的通用修复承接。
- [用途路由](aicc-user-centric-routing-todo.md)：AICC 不自动换模型。本地模型等不到资源或内存不足时返回真实错误，备选只来自用途表里手工配置的“不可用时”策略。
- [AI Center PRD](../product/ai_center/AI_Center_PRD.md) §5.4、§8 写的是“安装模型统一跳转 Store”，按 Q10 要改这两节。`doc/aicc/aicc-mgr.md:168-172` 写的“没有部署 RPC”和“七个”可部署模型也要更新。

## 6. 裁决

### 6.1 第一轮（2026-12-02）

| # | 问题 | 当时的建议 | owner 的答复（原话） | 落到哪里 |
| --- | --- | --- | --- | --- |
| Q1 | “调度到有合适的资源的位置”第一期只做节点内，跨节点放第二期，可以吗？ | 可以 | 可以，不过流程上最好还是走一次调度器（分离资源申请和资源分配），只是分配策略简单。 | §4.7：每次加载都是“申请 → 分配 → 执行”。哪个调度器见 N1 |
| Q2 | 引擎怎么分发：扩展包的在线项，还是服务自带下载表？ | 在线项 | 好。本地推理引擎这个领域在高速演进，我们要允许用户在我们支持的引擎里更换推理引擎（一个本地推理模型有权重部分和推理引擎部分组成）。推理引擎除了决定速度，一般还决定用什么协议访问。 | §4.5：模型 = 权重 + 引擎，`model.set` 可以换引擎，引擎声明权重格式和协议；§4.10：入口不翻译协议；§4.11：AICC 一侧怎么表达 |
| Q3 | AMD 显卡默认用哪个后端？ | Vulkan，ROCm 可选 | 按你建议，反正我们也是要支持推理引擎可选的。 | §4.5 |
| Q4 | 权重下载做断点续传吗？ | 做 | 做 | §4.6：按 chunk 续传 |
| Q5 | 权重放 `data/cache` 还是 `data/srv`？ | cache | 下载源都是我们重打包后的namned data源。可以利用我们自己的ndn机制（参考aimeta.buckyos.org） | §4.6 整节按这条写。原来问的“放哪个分区”见 N8 |
| Q6 | idle 退出时间默认多少？允许常驻吗？ | 默认 300 秒，允许常驻 | 按建议.从分布式系统的设计上，idle其实和系统资源池的宽松度有关。绝对宽松的时候idle可以是无限大（内存换首次响应速度） | §4.9；后半句作为第二期的回收策略记在 §4.13 |
| Q7 | 新模型放不下时，可以让空闲但没到 idle 时间的模型提前退出吗？排队最多等多久？ | 可以提前退出；最多等 120 秒 | 不能，必须等。否则很容易反复切换。 | §4.7、§4.9：不抢占，`idle_exit_secs` 同时是最短保留时间。等待上限见 N6 |
| Q8 | 本地模型对受策略限制的账号怎么计价？ | 登记实例时写一条 0 价格项 | AICC视作普通Provider，不做特殊处理。（管理员可以配置使用本地模型也扣credit） | §4.11：不替管理员写任何价格项 |
| Q9 | 首批给哪些模型写安装清单？ | `qwen3.5-4b`、`qwen3.5-27b`、`qwen3.6-35b-a3b`；上游官方优先 | 按建议。 | §4.6 |
| Q10 | 模型页直接部署，不再“统一跳转 Store”，可以吗？ | 可以 | 可以，现在权重都是我们官方发布的。 | §4.12；§2 不做“用户自带权重” |
| Q11 | 把 `qwen3_tts_server` 收编为第二个引擎放进本单吗？ | 放进本单，排在最后 | 尽量用 推理引擎 + 权重模型 的模式吧，第二期再讨论也可以 | 移到第二期（§4.13） |
| Q12 | 真机验证用什么设备？ | RTX 3060 直通给测试 VM | 可以。测试的时候暂停win11gamer那个虚拟机 | §8 平台验证 |
| Q13 | 名字：服务 `local-models`、扩展包 `ext-llm`、Known Provider `buckyos-local`、实例 `local` | 就用这组 | 好 | 全文 |
| Q14 | Linux 上引擎进程以 root 运行，第一期接受吗？ | 接受，记为风险 | 可以 | §4.8、§9 |

### 6.2 第二轮（2026-12-02）

这些是我照着第一轮的答复改方案时自己做的取舍，owner 随后逐条答复。N1、N3、N4、N7、N8 的答复和我的建议不同，方案已按答复重做。

| # | 问题 | 当时的建议 | owner 的答复（原话） | 落到哪里 |
| --- | --- | --- | --- | --- |
| N1 | Q1 说的“走一次调度器”，是 `local-models` 内部的调度器模块，还是平台的 `kernel/scheduler`？ | 内部模块 | kernel/scheduler | §4.7：资源分配由平台调度器做，`local-models` 里没有调度器模块，也不起进程 |
| N2 | 安装清单用 config_feed 发布，还是只随服务包发布？ | config_feed | 用config_feed | §4.6 |
| N3 | “重打包”是否只切块，不改字节，不自己量化？ | 是；清单钉内容的 `clist` | 就是构造cyfile / cydir ,得到objectid | §4.3、§4.6：权重子包的 PackageMeta 钉 `cydir` 的 ObjId；按 PIKG 的 `dir` 形式做，ObjId 可以重现 |
| N4 | “引擎决定协议”在 AICC 一侧怎么表达：一个实例，还是每种引擎一个实例？ | 一个实例 `local` | 从调度器的角度 一个权重模型 = 1个appid, 推理引擎+权重模型 = app_instance (占用指定node的资源) | §4.3：模型是 App，引擎进程是它的实例；§4.8：实例由 node_daemon 执行。答复没有直接谈 AICC 一侧，见 M8 |
| N5 | 官方权重源放在哪？ | 由运维定 | 可以，配置文件肯定放aimeta，不过权重模型比较大，后续会提交下载服务（提供chunkid get） | §4.6：模型 App 的 AppDoc 在 aimeta 的订阅源里；内容从下载服务取，见 M7 |
| N6 | 等资源的规则：合计最多 840 秒；预计等不到的立即返回；不做公平性 | 可以 | 按你的建议 | §4.9 |
| N7 | 可续传的下载写在 `local-models` 里，还是加进 `CyfsNdnClient`？ | 先写在本服务里 | CyfsNdnClient | §4.6、L3-1：改 cyfs-ndn 仓库 |
| N8 | 权重落盘仍放 `data/cache/local-models` 吗？ | 放 cache，不进 named store | 放cache,下载放到named store中（有Local Link）.未来这个架构也可以支持分布式化（推理引擎自己从分布式的named store中加权重） | §4.6：文件在 cache 分区，同时以 Local Link 登记进节点的 named store；后半句记在 §4.13 |

### 6.3 第三轮（2026-12-02）

这些是我照着 N1–N8 的答复重做方案时自己做的取舍，owner 随后逐条答复。M1、M6 的答复和我的建议不同，M7 指明了下载服务是什么，方案已按答复重做。

| # | 问题 | 当时的建议 | owner 的答复（原话） | 落到哪里 |
| --- | --- | --- | --- | --- |
| M1 | 模型 App 怎么建？AppId 用哪个名字空间？ | `local-models` 按签名的清单在本地生成 AppDoc，直接向调度器提交安装计划，不经过应用安装器 | 发布一个权重模型就相当于发布一个App | 和建议不同。§4.3：模型是标准的 App，DID 照我们发布别的 App 的写法；§4.6：发布产出 AppDoc 和 PackageMeta，安装走标准的应用安装流水线；`local-models` 不再安装模型。AppDoc 发布到哪里，答复没有直接谈，见 P1 |
| M2 | 调度器里的资源账管多大范围？ | 只管模型 App，别的 App 的调度不动 | 按建议。安装的时候应该能在必要的时候告诉用户：模型在当前环境没有资源启动 | §4.7 第 4 点。后半句：§4.6“资源够不够，安装前告诉用户”、§4.12；是提示还是拦住见 P4 |
| M3 | 每次冷启动要多等调度器和 node_daemon 各一轮，最多约 10 秒；idle 退出也晚这么久才让出资源。接受吗？ | 第一期接受，DV 里量出实际数字 | 接受。本来idle就是一种典型的调度控制的资源切换逻辑 ） | §4.7、§4.9：idle 退出也走调度器。计时器放在哪是我的理解，见 P5 |
| M4 | `local-models` 用什么权限？ | 放进 `system` 角色 | system | §4.4 |
| M5 | 量化档怎么对到 App？ | 一个量化档一个 AppId；一个 Zone 里同一个目录模型只装一个量化档 | 原则上，如果量化只是为了适配不同的硬件，是可以用subpack机制的，但现在的经验量化会影响效果，应该用不同的appid | §4.3：一个量化档一个 App。只为适配硬件的变体用子包，第一期没有这种情况（§2、§4.13）。同一个目录模型能不能同时装几档，答复没有谈，见 P6 |
| M6 | 第一期模型放在哪个节点？ | 钉在 `local-models` 所在的节点 | beta2.2 只有1个节点，标准做法是调度器看哪个节点有资源且不排斥就可以用 | 和建议不同。§4.7 第 2 点：调度器在候选节点里选，不钉。“不排斥”第一期落成“管理员没有在这个节点上关掉本地模型”。beta 2.2 只有一个节点，所以内容送到别的节点、入口连到别的节点仍在第二期（§4.13） |
| M7 | 下载服务的接口怎么约定？ | `GET <前缀>/<ObjId>`，返回完整内容，不要求 Range 和专门的响应头 | 看cyfs-ndn-dir的支持 | §4.6“下载服务”：下载服务就是 cyfs-ndn-dir，客户端用它现有的按 id 取的接口。对照代码它还差四件事，见 P3 |
| M8 | AICC 一侧还是一个实例 `local` 吗？ | 是 | 是，local这里是local-network了~ | §4.11：一个实例；local 指 Zone 的本地网络，`local_inference` 的含义是数据不出 Zone |

### 6.4 第四轮（2026-12-02）

这些是我照着 M1–M8 的答复重做方案时自己做的取舍，owner 随后逐条答复。P2 补充了节点怎么拿权重，P6 的答复和我的建议有一半不同，方案已按答复修改。

| # | 问题 | 当时的建议 | owner 的答复（原话） | 落到哪里 |
| --- | --- | --- | --- | --- |
| P1 | 发布一个模型 App，AppDoc 发布到哪里？现在没有“别的 Zone 能按标识解析到我们发布的 App”的路径 | 作为 config_feed `local-models` 命名空间的条目发到 aimeta，Control Panel 解析标识时认它；通用的发布路径做出来以后搬过去 | 按设计，目前所有的权重都是官方发布的（和系统支持的模型列表一起），因此可以放在aimeta.buckyos.org的配置里做更新。安装包有预装的 | §4.6“AppDoc 怎么到达 Zone”：和 AICC 的模型目录在同一次发布里更新，仍是单独的命名空间。“安装包有预装的”我理解为订阅内容的预装版本，不是预装权重。不再把它当成临时载体 |
| P2 | 权重在哪里下载？ | 在标准安装流水线的取内容阶段，也就是 Control Panel 所在的节点 | node_daemon启动app也有类似的逻辑，通过named_store来。下载完成说明named_store里有了（这个是zone级别的） | §4.6：下载在安装流水线里，下完就在 named store 里。§4.8：节点启动模型时向 named store 要权重，不靠约定目录。多节点时节点从 Zone 的 named store 取，放第二期（§4.13） |
| P3 | cyfs-ndn-dir 要补的四件事谁来做？ | cyfs-ndn 的 `main` 上已经有的直接用，没有的在本单里做 | 用真实需求完善cyfs-ndn-dir | §4.6“下载服务”、L3-2：四件事都在本单里做 |
| P4 | 当前环境没有资源启动这个模型时，安装是提示，还是拦住？ | 提示，并要求再确认一次，不拦；AppDoc 的 `req_capbilities` 第一期不填 | 按你的建议。 | §4.6“资源够不够，安装前告诉用户” |
| P5 | idle 的计时器放在哪里？ | 放在入口里；让出资源走调度器 | 按你的建议 | §4.9 |
| P6 | 同一个目录模型的两个量化档可以同时装吗？ | 第一期一个 Zone 只装一档：界面上拦；万一装了两档，`local-models` 只对外提供先装的那个 | 底层可以，先在界面上拦着。 | 和建议有一半不同。界面上拦（§4.12）。底层不拦：两档都装得上、都能用，后装的一档有自己的模型名（§4.11） |

### 6.5 没有列成问题的取舍

这几处是我定的，没有单独问。owner 可以随时改，改动都不大。

| 取舍 | 我定的 | 在哪里 |
| --- | --- | --- |
| 第二个量化档叫什么 | 第一档用目录里的模型 id；后装的档用“目录 id 加量化档”。名字装好时定下来，之后不变。界面放开之前只有测试会走到 | §4.11 |
| `model` 类型的内容类别 | 按“在节点上执行代码”算，因为权重由以 root 运行的第三方引擎解析。签名可信时风险等级是中，不影响安装 | §4.3 |
| 升级时旧权重留不留 | 新版本换了权重时不留旧的那份，也就不支持回退到上一个版本。留的话磁盘占两份 | §4.6 |
| 同一个模型 App 被两个管理员各装一次 | 界面上显示已安装；真的装了两次时，`local-models` 只用先装的实例 | §4.3 |
| 安装对话框 | 用系统现成的安装对话框，不在模型页另做一个。引擎和后端不在安装时选 | §4.12 |

## 7. 任务

改动落在三个仓库：buckyos（服务、调度器、node_daemon、安装器、界面）、cyfs-ndn（下载客户端、cyfs-ndn-dir）、buckyos-websdk（发布工具）。

建议的做法：先做 L0，再冻结下面这些接口，然后按包并行。

冻结的接口：`local-models` 的设置 schema；PackageMeta 里 `model` 段的 schema；config_feed `local-models` 命名空间的条目格式；spec 的 `model` 段和实例配置的 `model` 段；`nodes/<节点>/model_runtime/` 下三个键的格式；kRPC 的请求和响应；入口的错误码；引擎说明表和引擎启动器 trait；“绑定、查账、最早可用时间”那个纯函数的签名；`CyfsNdnClient` 新接口的签名。

各包怎么脱开依赖：L5 和 L7 对着纯函数和假的控制面开发；L6 用测试引擎，不依赖真引擎；L3 和 L4 对着本机起的 cyfs-ndn-dir 和本机的测试订阅源，不等官方的；L9 对着 mock。

**发布前置。** 有三件事不在本仓库的代码里，要 owner 或运维来做：

1. 下载服务上线，并放上首批权重（N5、M7）。
2. 在官方订阅源上发布 `local-models` 命名空间。
3. cyfs-ndn 和 websdk 的改动合进各自的 `main`（§4.6）。

缺了前两件，功能在本机的测试源上能跑通，但产品里点“部署”装不上东西。缺了第三件，buckyos 这边不能提交。

### L0 核对（先做，结论写回 §3）

- [x] **L0-1** AICC：`provider.add` 接受空库存吗；`standard-models` 发现遇到“id 恰好等于目录模型 id”时的匹配结果，它读不读身份和不支持的特性；一个实例挂了多个协议客户端时怎么给一个模型选客户端（`frame/aicc/src/protocol/binding.rs`）；目录里的 `max_context_tokens` 在路由和请求构造里怎么用，本地实例上下文更小，应该在哪一层覆盖；同一个实例下两个模型对到同一个目录模型时，库存、路由和模型页各是什么表现（P6）。
- [x] **L0-2** 用真实的 Qwen GGUF 实测：思考开关、工具调用、JSON Schema、图片输入在 `llama-server` 上各对应什么请求参数，哪些不支持。
- [x] **L0-3** App 类型和安装流水线：
  - 所有按 App 类型分支的地方，遇到 `model` 各应该怎样。调研时找到这些，动手前重新搜一遍：buckyos-api 的 `app_doc.rs`、`app_install.rs`、`pikg_trust.rs`、`pikg.rs`、`product.rs`、`app_lifecycle.rs`；Control Panel 的 `app_installer.rs`、`app_install_driver.rs`、`app_install_deployer.rs`、`app_install_frontdoor.rs`、`app_servcie_mgr.rs`；调度器的 `system_config_agent.rs`、`app.rs`；node_daemon 的 `app_loader.rs`；桌面的 `sysdlg/app_installer/session.ts`、`app/backend-apps.ts`、`app/app-service/`；websdk 的类型表。
  - `AppDoc::validate` 和安装计划的校验对 `model` 类型要改哪些；`doc/pikg/types.md` §6 的门槛逐条对。
  - 本 Zone 登记的 AppDoc 现在得到哪一级解析证据；怎样让订阅源里验过签的 AppDoc 得到和“已锚定”同级的证据（§4.6）。
  - 不自动启动的安装，最后一个阶段等什么；spec 以 `stopped` 创建时调度器会不会建实例。
  - Control Panel 重启后，安装任务从哪个阶段接着做。
  - 卸载时内容是怎么释放的，`dir` 形式要补什么。
  - `local-models` 和调度器都会写同一个 spec，怎样用带版本的写避免互相覆盖。
  - 谁有权提交安装，要核对。
- [x] **L0-4** node_daemon：`ensure_run_item_state` 在目标是停止、实例还没部署时做什么；部署函数长时间不返回时现在怎么处理；`native_app.rs` 的进程记录、就绪判断、退避、node_daemon 退出后子进程的去向（Linux 和 Windows）；node_daemon 里拿本机 named store 的写法；它为自己请求在线项的最小路径；原生进程怎么找到 `tools/online/<在线项>`（参照 `frame/opendan/src/browser/process.rs:58-111`）；在线项换版本时旧文件正被引擎进程占用会怎样，尤其是 Windows。
- [x] **L0-5** 调度器：App 的 `ServiceSpec` 在哪里生成，`is_spec_changed` 比较什么；`NodeItem.resources` 的现状；实例从挂起恢复运行的代码路径；“放不下就作废整轮”的代码路径；端口怎么分配给 App，模型 App 要不要在 `spec_config` 里声明端口；调度器多读一个 `model_runtime/status` 会不会让它每轮都认为状态变了。
- [x] **L0-6** 上游包的内容：Linux 的 `cudart-llama-*` 里有没有引擎本体；CUDA 12.x / 13.x 各自要求的最低驱动版本；macOS arm64 构建的最低系统版本；`ubuntu-*` 构建要求的 glibc 版本；ROCm 构建要不要另装运行库；`--list-devices` 的输出格式。
- [x] **L0-7** 不靠引擎的硬件探测在各平台能拿到什么：Linux 上 `/sys/class/drm` 里的显存、`nvidia-smi` 的输出；macOS 的统一内存；Windows 上的做法。静态 musl 构建的 node_daemon 能不能执行这些外部程序。
- [x] **L0-8** cyfs-ndn：
  - 客户端：ObjId 在 URL 路径里的写法；`resp=raw` 的行为；给每个请求单独设超时的写法；named store 登记和删除 Local Link、pin 和取消 pin 的接口；判断一个 `cydir` 的闭包是否完整、查一个 chunk 的 Local Link 指向哪个文件的接口（§4.8）；本地 `[patch]` 的写法。
  - cyfs-ndn-dir：§4.6 列的四处，`main` 上现在各是什么状态；怎样把一个目录标记成要对象化的目录；它做出的 `cydir` 和 PIKG 的 `dir` 形式逐字节差在哪（FileObject 带哪些字段、目录对象带不带 `meta`）。
- [x] **L0-9** config_feed：`FeedConsumer` 的最小实现；源目录的 `feed.layout.json` 怎么写；官方源还没发布这个命名空间时，客户端是不是按 `not_published` 处理、不报错（订阅源列表是所有使用者共用的）。Control Panel 现在只管订阅源和信用表的设置，自己不是使用者；它作为使用者时，订阅到的 AppDoc 怎样登记给解析器、订阅更新后怎样跟着更新。
- [x] **L0-10** 进度：安装任务的进度现在只到阶段。怎样带上字节数并出现在桌面托盘（参照 `frame/control_panel/src/download_mgr.rs:428-469`）。
- [x] **L0-11** websdk 的 `buckyos pikg`：种类是怎么定义的；AppDoc 和 PackageMeta 在哪一步生成、怎么签名；增加一个“内容按引用给出、不打包”的种类要动哪些地方；`walkDirClosure` 能不能直接用来校验下载服务上的闭包。

### L1 `local-models` 服务骨架

- [x] **L1-1** 新 crate 并接入系统：workspace、`bucky_project.yaml`、buckyos-api 的常量和 client、`system_config_builder.rs`、`rbac_config.rs`（M4）、三份停止脚本、`doc/port_usage.md`。
- [x] **L1-2** 设置的读写、kRPC 骨架、两种鉴权（会话、Bearer key）。
- [x] **L1-3** buckyos-api 里的引擎说明表（§4.5）。

### L2 引擎与硬件（node_daemon 一侧）

- [x] **L2-1**（12-03 补上发行：安装器改完、ext-llm 1.0.0 发布，见 §10.6）扩展包 `ext-llm`：清单和各平台的在线项（地址、SHA256、字节数全部实际下载核对），`pikg doctor` 通过，随系统预装并默认启用，来源和许可记录。
- [x] **L2-2** 引擎启动器 trait 和 llama.cpp 启动器。验收：能起、能判就绪、能停；node_daemon 被强杀后引擎进程不残留、重启后不重复起；默认日志里没有请求正文。
- [x] **L2-3** 两级硬件探测和后端选择；读 `model_runtime/settings`，写 `model_runtime/status`。
- [x] **L2-4** 测试引擎：一个小程序，可以设定启动耗时、声称占用的内存、处理耗时，可以指定在启动时或处理中崩溃。它作为第二种引擎登记，读同一种权重格式，提供一个和 llama.cpp 不同的路径，用来验证换引擎。只在测试构建里登记，不进发布包。

### L3 发布与内容（cyfs-ndn、websdk）

- [x] **L3-1** cyfs-ndn：`CyfsNdnClient` 的可续传 `cydir` 下载和它的测试（§4.6）。验收：下载中断网再恢复能接着下；进程被杀再启动能接着下，已完成的块不重取；某一块内容不对时丢弃并重取；文件整体校验不过就不改名、不登记；完成后本机 named store 能按 chunk id 读到内容，`cydir` 能按 id 取到；现有接口的测试全过。
- [x] **L3-2** cyfs-ndn：cyfs-ndn-dir 的四处（§4.6、P3）和测试。验收：一个带有超过 32 MiB 文件的目录对象化以后，`cydir`、每个 `cyfile`、chunk list、每个 chunk、另外放进去的 PackageMeta 都能按 id 取到；闭包通过 `dir` 形式的校验；把同一份文件换一个目录、改掉修改时间再对象化，得到同一个 `cydir` id；L3-1 能把它完整取回。
- [x] **L3-3** websdk：`buckyos pikg` 的 `model` 种类（§4.6）。验收：产出的 AppDoc 通过 `AppDoc::validate`；PackageMeta 的 id 等于 AppDoc 里的 `pkg_objid`；同样的输入做两次得到同样的对象 id。
- [x] **L3-4** config_feed 的 `local-models` 命名空间：条目格式和校验、源目录、预装版本、锁文件检查进 cargo test。
- [x] **L3-5** 首批模型 App（Q9）：核对上游和许可，对象化，做出 AppDoc 和 PackageMeta，写进订阅的源目录。做到“在本机起的下载服务和本机的测试订阅源上验证通过”为止；把权重放上官方下载服务、签发官方的 `local-models` 命名空间是对外的动作，要 owner 确认后再做。

### L4 安装流水线（buckyos-api、Control Panel）

- [x] **L4-1** `AppType` 的 `model`：L0-3 列出的所有按类型分支的地方；按 `doc/pikg/types.md` §6 的门槛登记（§4.3）；给 `model` 开放 `dir` 形式的子包；两份包文件的 reader 拒绝 `model` 类型；共用向量里的样例。
- [x] **L4-2** 解析：Control Panel 订阅 `local-models` 命名空间，把验过签的 AppDoc 登记给解析器，订阅更新后跟着更新（P1）。
- [x] **L4-3** 检查、计划、取内容、校验：`apps.inspect` 给出总大小、磁盘剩余、适配判断、许可；内容形式 `dir`；用 L3-1 的接口取，带每块的超时、续传、字节进度、取消；Control Panel 重启后接着下；装好时不等实例运行。
- [x] **L4-4** 保留、升级和卸载：记账认 `dir` 形式；升级换了权重时不留旧的那份；卸载时删掉文件、Local Link 记录和 pin。
- [x] **L4-5** 回归：现有各类型（容器应用、网页、Agent、AIWorkspace 包、扩展包、Skills）的安装、升级、卸载测试全过。

### L5 平台调度

- [x] **L5-1** spec 的 `model` 段、实例配置的 `model` 段、模型 App 的运行方式（`app_run_mode`）。
- [x] **L5-2** buckyos-api 里的纯函数：按容量选节点和设备、查账激活、最早可用时间（§4.7）。单元测试覆盖 §8 列的每条规则。
- [x] **L5-3** 调度器接入：读内存池和 `model` 段；候选节点（M6）；绑定和重新绑定；激活前查账；先来先得；放不下时跳过；变化检测。
- [x] **L5-4** 回归：现有的调度器测试全过；系统里没有模型 App 时，调度器写出的结果和改动前完全相同（加一个对比测试）。

### L6 节点执行

- [x] **L6-1** 运行时 `Model`：后台部署（引擎在线项、从 named store 拿权重）、启动、就绪判断、停止、状态。
- [x] **L6-2** 先停后起；启动失败和崩溃的上报；实测内存；`model_runtime/models/<AppId>`。
- [x] **L6-3** 卸载时的清理。
- [x] **L6-4** 回归：现有 App 和 Agent 的部署、起停不受影响；引擎的在线项在下载时，别的实例照常起停。

### L7 入口与运行设置（`local-models`）

- [x] **L7-1** 目录：订阅 `local-models` 命名空间；`catalog.list` 和适配判断；`hardware.get`、`engine.list`、`engine.select`、`device.set`。
- [x] **L7-2** 发现装上和卸掉的模型 App；给新的 spec 填 `model` 段（带版本的写），定模型名（§4.11、P6）；同一个模型 App 被装了两次时只用先装的实例。
- [x] **L7-3** 入口：按 `model` 分发、按引擎说明里的路径转发、等待期间挂起、同一模型的并发请求共用一条申请、响应体流式转发、multipart、每个模型的并发槽。
- [x] **L7-4** 等待规则、时间预算、启动失败后的退避、错误码（§4.9、§4.10）。
- [x] **L7-5** idle 退出（拒绝小于 60 的值）；`keep_loaded`；`model.load`、`model.unload`、`model.set`（含换引擎）、`model.list`；服务重启后从 system-config 恢复；实测内存写回 spec。

### L8 接入 AICC

- [x] **L8-1** Known Provider、Provider Rules，以及 L0-1 定下来的发现方式；更新快照、生成文档、`feed.lock.json`。
- [x] **L8-2** 实例登记：key、`timeout_ms`。重复启动不重复登记。
- [x] **L8-3** 模型装上、卸掉、换引擎后的库存刷新。
- [x] **L8-4** AICC 的通用修复（§4.11 的两处）。
- [x] **L8-5** 本地实例的能力覆盖（按 L0-1、L0-2 的结论）。

### L9 界面

- [x] **L9-1** 部署：模型详情里的量化档列表；系统安装对话框为 `model` 类型显示大小、磁盘、适配提示（M2）、许可；已装一档时拦住别的档（P6）。
- [x] **L9-2** 本地模型列表和设置，含换引擎、等待资源的状态、删除。
- [x] **L9-3** 硬件与引擎面板。
- [x] **L9-4** datamodel、mock、全部语言文件、e2e。
- [x] **L9-5** 别处的显示：桌面不给图标；应用管理里类型是“模型”、没有“打开”；安装向导和货架遇到 `model` 类型不报错。

### L10 文档

- [x] **L10-1** 新文档 `doc/aicc/local_models.md`：架构、模型 App 的组成（AppDoc、PackageMeta 的 `model` 段、spec 的 `model` 段）、各个键的格式、目录和持久数据格式、接口、错误码、等待规则、怎样加一个引擎、怎样发布一个模型 App。
- [x] **L10-2** 更新 `doc/arch/04_scheduler.md`（预留账、激活前查账），`doc/App 安装协议.md`（`dir` 内容、订阅源里的 AppDoc），`doc/pikg/types.md` 和 `doc/pikg/format.md`（新类型、`dir` 形式的开放），AI Center PRD §5.4、§8，`doc/aicc/aicc-mgr.md`，`doc/port_usage.md`，`doc/path_usage.md`，`doc/arch/config_feed.md`（新增的命名空间）；cyfs-ndn 里 cyfs-ndn-dir 的需求文档。
- [x] **L10-3** 实施记录写在本文末尾：落点、替 owner 定的取舍、偏差和没做的、测试结果。

### 第二期

多节点、通用的 App 发布路径、按硬件选子包、引擎直接从 named store 读权重、第二个引擎（TTS）、随资源池变的回收策略、立即调度、安装前的能力检查，只有方向（§4.13），动手前另出设计。

## 8. 测试与 DV

**纯函数（buckyos-api，单元测试）。** 一个节点，内存池只放得下一个模型：

- A 在运行，B 提交申请：B 不被激活，A 不被挂起。
- A 的 spec 置为 `stopped` 后的下一次计算：A 的预留归零，B 被激活。
- B、C 先后申请同一个池：按 `requested_at` 的先后激活；C 更小、放得下也不越过 B。
- 两个模型用不相干的池：互不影响，可以同时激活。
- `device` 是 `auto`：完全放得进 GPU 的选 GPU；放不进但加上系统内存够的选“部分在 CPU”，同时在两个池里记预留；都不够的不绑定。
- 没有独立显存的节点（Apple Silicon、核显）：只记系统内存池。
- 实例挂起时改 `need_mb` 使原来的放法不成立：重新绑定；实例在运行时不动它。
- 最早可用时间：占着池的是常驻模型时返回“永不”；否则返回各占用者让出时间里够用的最早一个。
- 两个节点（M6）：只有一个放得下时选它；都放得下时选能完全放进 GPU 的；管理员关掉了本地模型的节点不选。

**调度器测试：** 上面的规则在调度器的一轮里产生正确的实例状态和节点配置；有一个哪儿都放不下的模型 App 时，别的 spec 照常调度；没有模型 App 时结果和改动前相同（L5-4）。

**cyfs-ndn 测试：** L3-1、L3-2 的验收项，对着测试里起的 cyfs-ndn-dir。

**websdk 测试：** L3-3 的验收项。

**安装流水线测试（Control Panel，对着本机起的下载服务和测试订阅源）：**

- 按标识安装一个模型 App：解析到订阅源里的 AppDoc，安全等级是“可信签名”；检查结果里有总大小、磁盘剩余和适配判断；内容取完、闭包校验通过后才有 spec；spec 是 `stopped`，安装任务不等它运行就结束。
- 没签名的、签名人不在信用表里的条目：按标识解析不到。断网时预装的版本可以解析。
- 取内容中途杀掉 Control Panel 再启动：安装接着做，已完成的块不重取。
- 闭包里缺一个 chunk，或某个文件内容不对：安装失败，不建 spec。
- 磁盘不够时检查阶段就报，不开始下载。
- 升级到换了权重的新版本：旧权重被删掉；权重没变的升级不重新下载。
- 卸载后文件、Local Link、pin 都清掉。
- 一个 `.pikg` 文件里的 AppDoc 类型是 `model`：被拒绝。
- 现有各类型的安装、卸载不受影响（L4-5）。

**node_daemon 测试（测试引擎，不需要 GPU）：** 部署在后台进行，不阻塞别的实例；目标是停止时也会部署；named store 里没有这份权重时报部署失败并写明原因；启动后在引擎就绪前不报“已启动”；同一轮里先停后起；启动时崩溃会上报原因、不反复重启；node_daemon 被强杀后重启，引擎进程被接管。

**入口测试（假的控制面）：**

- 冷模型的第一个请求提交申请并在就绪后成功；等待期间到达的 5 个请求只提交一次申请。
- 空闲满 `idle_exit_secs` 后 spec 被置为 `stopped`；退出过程中到达的请求由一次新的申请来服务。
- A 的 idle 时间比 B 的时间预算长：B 立即得到 `resource_busy`，消息里有 A 的名字和预计时间，没有提交申请。
- A 设了常驻：B 立即得到 `insufficient_memory`。
- B 等待期间 A 又被使用：A 的计时清零，B 最后以 `resource_busy` 结束，申请被撤回。
- B 的调用方在等待时断开：申请被撤回。
- 加载超过 `load_timeout_secs`：spec 被置回 `stopped`，返回 `engine_failed`；随后的请求在退避期内直接失败。
- 换引擎：不重新下载，下一次请求由新引擎服务，精确模型名不变；请求新引擎不提供的路径得到 `unsupported_endpoint`。
- 服务重启：正在运行的模型继续可用，idle 计时重新开始。
- 新装的模型 App：`model` 段被填上，`/models` 里出现它。
- 同一个目录模型装了两档（P6，绕过界面）：两档都在 `/models` 里，名字不同，请求各到各的实例；先装的那一档名字不变。同一个模型 App 被装了两次：只用先装的实例。

**整体（本机 Zone，测试引擎）：** 安装器、调度器、node_daemon、`local-models` 一起跑上面的主要场景：安装 → 冷启动 → idle 退出 → 两个模型争一个池 → `model.unload` 后另一个加载 → 卸载。量出从提交申请到引擎进程启动的时间（M3）。

**真实引擎（CPU）：** 用一个很小的 GGUF 模型跑通对话和向量，进 CI 的可选任务。

**本机 Zone DV（经 AICC，脚本放 `test/aicc_test/`）：**

1. 本机起一个 cyfs-ndn-dir，把 `qwen3.5-4b` 的权重目录对象化；用 `buckyos pikg` 做出 AppDoc 和 PackageMeta；订阅源用 config_feed 的本机测试文件接入。官方下载服务上线后，改用官方源把第 2 步重跑一遍。
2. 模型页部署 `qwen3.5-4b`：打开的是系统的安装对话框，里面有大小、适配判断和许可；确认后看到按字节的进度；中途重启一次 Control Panel，下载接着进行。完成后模型出现在本地列表里，AICC 的 `models.list` 里出现 `qwen3.5-4b@local`；桌面上没有它的图标，应用管理里它的类型是“模型”。
3. 用精确模型和用途两种方式各发一次对话请求，第一次触发加载。带 `local_only` 的请求成功。
4. 把 idle 时间设成 1 分钟，1 分钟后进程退出、内存归还；再发请求能重新加载。
5. 再装一个模型，把内存池上限调到只放得下一个：交替请求两个模型，后一个等前一个到点退出后才加载，期间前一个没有被提前退出，两个引擎进程没有同时存在。
6. 停掉 `local-models`：请求返回带实例名的真实错误，没有换到别的 Provider；引擎进程仍由 node_daemon 管着。
7. AICC 先启动、`local-models` 后启动，不用手工操作就能用（验证 §4.11 的第 1 处修复）。
8. 价格（Q8）：没配价格时，受策略限制的账号被“未定价”拒绝；管理员在价格页给 `local` 配上价格以后可以用，并按价格扣 credit。现有的价格页如果配不了，记为发现，不在本单里做特殊处理。
9. 在模型页删除一个模型，在应用管理里卸载另一个：两条路结果相同，磁盘释放，named store 里的登记去掉，AICC 库存里不再有它。
10. `strace` 下确认推理期间引擎进程没有非回环连接；日志、任务记录和状态键里没有请求正文。
11. 本机 named store 能按 chunk id 读出权重的内容（N8）。
12. 没有资源启动的情况（M2）：把内存池上限调到放不下某个模型，安装对话框写明原因；确认后仍然能装上，请求得到 `insufficient_memory`；把上限调回去后能加载。

**平台验证：** 每类平台各做一遍“`hardware.get` 识别正确 → 自动选对后端 → 部署并推理 → 手动切换后端后仍能推理”。

| 平台 | 后端 |
| --- | --- |
| Linux + NVIDIA | `cuda`，再切到 `vulkan` |
| Windows + NVIDIA | `cuda` |
| Linux 或 Windows + AMD | `vulkan`，再切到 `rocm` |
| Linux 无 GPU | `cpu` |
| macOS Apple Silicon | `metal` |

设备（Q12）：NVIDIA 用开发机上的 RTX 3060（12 GB）。它现在直通给了 `win11gamer` 这台 VM，owner 同意测试期间停用那台 VM。直通的设备要等 VM 关机才释放，挂起不释放，所以做法是让 `win11gamer` 正常关机，把显卡直通给测试 VM，测完再把它开回来。Apple Silicon 和 AMD 的设备由 owner 指定；没有 AMD 设备时，AMD 只做到“Vulkan 构建在别的显卡上跑通”。

**验收对照原话的四条：**

1. 四类平台都能自动带上对的引擎；用户能改后端，也能给模型换引擎。
2. 能下载模型：来自我们自己的 Named Data 源，有进度、能续传、按 chunk 校验、能删除。
3. 默认按需加载；每次加载都经过平台调度器；资源不够时等，不抢占，不会把机器内存耗尽。
4. 每个模型服务能设 idle 退出时间，最少 1 分钟；退出后别的模型能用上让出的资源。

## 9. 风险

- **改的是调度器、node_daemon 和应用安装器。** 这三个组件出错影响所有服务和应用。对策是 M2 的范围限制、L4-5、L5-4、L6-4 的回归，以及“没有模型 App 时行为不变”的对比测试。
- **新的 App 类型会碰到所有按类型分支的代码**，而且分布在三个仓库里。漏掉一处，模型 App 可能出现在桌面上、被当成容器应用去拉镜像，或者让某个列表报错。L0-3 要把这些地方列全。
- **改动跨三个仓库，提交有先后。** cyfs-ndn 和 websdk 的改动要先合进各自的 `main`，buckyos 才能提交。
- **模型 App 只有官方订阅这一个来源**（P1）。别人发布的权重装不了，要等通用的发布路径。AppId 发布以后不能改，所以 DID 的写法要在发布第一批之前定死。
- **下载服务和官方订阅还不存在**（发布前置）。cyfs-ndn-dir 的四处缺口（P3）补上之前，官方源发不了权重。
- **同一个目录要在两套实现里算出同一个 id。** 一边是 cyfs-ndn-dir 的对象化，一边是 `dir` 形式的校验代码。差一个字段，发布出去的 AppDoc 就对不上内容。L3-2 的验收里专门有一条。
- **续传是新写的，而且写在 cyfs-ndn 里。** 它是下载里最容易出错的一段，靠“文件取完后整体再校验一遍”兜底。
- **下载的粒度是 32 MiB。** 很慢的网络上一块可能取不完就超时，然后反复重取。每块 1800 秒的超时相当于要求不低于约 19 KB/s。
- **下载在 Control Panel 的进程里做**（P2）。几十 GB 的下载期间 Control Panel 重启会打断它，靠续传接上；这一段要专门测。
- **多节点的 Zone 上第一期不完整。** 节点现在只读得到本机 named store 里的内容（P2），而调度器可以把实例绑到别的节点（M6）。那时节点会报“named store 里没有这份权重”，模型用不了，直到第二期。beta 2.2 只有一个节点，遇不到。
- **冷启动多等几秒**（M3，已接受）。加上模型自己的加载时间，第一次请求可能要几十秒。
- **记账用的是预留量，不是实际占用。** 别的进程（桌面程序、别的 App）占掉显存或内存时，账上够、实际不够。对策是内存池留余量、管理员可以调上限、引擎的 `--fit` 兜底；估少了仍可能让机器换页或被系统杀进程。
- **第二个量化档只有测试覆盖**（P6）。底层允许、界面拦着，这条路径没有人在界面上走过；放开之前它的模型名和在 AICC 里的表现都可能要调整。
- **安装前的提示只是提示**（P4）。管理员确认后可以装上一个启动不了的模型，它占着磁盘，请求得到 `insufficient_memory`。
- **等待可能很久。** 占着内存池的模型 idle 设得长、或者一直有人用时，别的模型等不到（N6）。对策是错误消息和界面写明谁在等谁，由管理员调整。
- **入口和调度器对同一件事各算一遍。** 入口估“等不等得到”，调度器决定“激不激活”。两边用同一个函数，但读到的数据可能差一轮，入口说等得到而调度器晚一轮才激活是正常的；入口的时间预算要留出这一轮。
- **上游预编译包的兼容性。** glibc 版本、macOS 最低版本、显卡驱动版本都可能让某些机器跑不了。探测阶段要能发现并说清原因；`auto` 时退到 CPU。
- **目录里的能力与本地实例不符**（上下文长度、联网搜索、思考档位）。路由可能把本地模型选给它做不了的请求。L0-1、L0-2 的结论决定这一点处理得好不好。
- **llama.cpp 变动快。** 参数和行为会变。引擎构建钉版本，引擎说明里写支持的版本范围，升级引擎要重跑 L2-2 和 DV。
- **在线项没有续传。** CUDA 的包加运行库有 600–800 MB，弱网下可能要重下几次。
- **第三方内容以 node_daemon 的身份运行。** 引擎是第三方二进制，权重文件由它解析，Linux 上是 root（Q14，owner 已接受）。对策只有“钉摘要、只发布审过的来源”；第一期没有沙箱。
- **引擎的 key 写在 spec 里。** 能读模型 App 的 spec 的身份都能读到它，拿到后可以在本机绕过入口直接用引擎。第一期接受。
- **磁盘。** 权重会很快占满小盘。下载前检查空间，界面上始终显示占用；没有做“装到另一块盘”。
- **Windows 上的文件占用和进程残留。** 引擎进程在跑时替换在线项、node_daemon 崩溃后留下的进程，都要专门验证（L0-4、L2-2）。

## 10. 实施记录（2026-12-02 至 12-03）

全部未提交。三个仓库都在 `main` 的工作区里：buckyos、cyfs-ndn（9 个文件）、buckyos-websdk（44 个文件，大部分是 `dist/` 重建）。buckyos 用 `src/.cargo/config.toml` 的 `[patch]` 把 cyfs-ndn 的六个 crate 指到本机 `/home/lzc/projects/cyfs-ndn`（这个文件不进 git）。

### 10.1 落点

| 任务 | 落点 |
| --- | --- |
| 冻结接口、L1-3、L5-1、L5-2 | `kernel/buckyos-api/src/local_models.rs`（常量和键、PackageMeta 的 `model` 段、订阅条目、spec 和实例的 `model` 段、节点的三个键、引擎说明表、放置和记账纯函数、kRPC 类型、`ModelInspectInfo`、错误码、`served_name_for`、`model_app_name`）；`app_doc.rs` 的 `AppType::Model`；`AppServiceSpec.model`、`AppServiceInstanceConfig.model` |
| L1、L7 | 新 crate `frame/local_models`：`feed.rs`（命名空间 `local-models`，服务和 Control Panel 共用）、`control.rs`、`service.rs`、`rpc.rs`、`entry.rs`、`server.rs`、`aicc.rs`、`main.rs`、`tests.rs`；接入 `Cargo.toml`、`bucky_project.yaml`、`rbac_config.rs`、调度器的 `system_config_builder.rs` 和 `main.rs`、三份停止脚本、`rootfs/bin/local-models/`、`node_control.rs` 的 `PROCESS_KILL_BASELINE` |
| L2、L6 | `kernel/node_daemon/src/model_runtime/`（`detect`、`engine`、`llama`、`test_engine`、`process`、`weights`、`tests`）；`app_loader.rs`、`run_item.rs`、`app_mgr.rs`、`node_daemon.rs`、`service_pkg.rs`；测试引擎 `src/test/model_engine_stub/`；扩展包 `publish/exttool/ext-llm/`（llama.cpp b12774，8 个在线项）和 `tools/prepare_ext_tools.py` 的 `add_llm` |
| L3-1、L3-2 | cyfs-ndn `ndn-toolkit`：`cyfs_ndn_dir_pull.rs`（`pull_dir_resumable`、`release_pulled_dir`）、`cyfs_ndn_dir_server.rs`（32 MiB chunk、PIKG `dir` 闭包、`.cyobj` 按 id 发布）、`cyfs_ndn_client.rs`（单请求超时）、`examples/ndn-dir-serve.rs`、三组测试、`doc/ndn_dir_router 需求.md` |
| L3-3 | websdk：`src/pikg/model.ts`（新）、`appdoc.ts`、`graph.ts`、`cli/modules/pikg*.ts`（`init/doctor/build --kind model`，`pack` 拒绝）、`cli/tests/pikg_test.ts`、`pikg_vectors_test.ts`、`doc/modules/pikg.md` §10 |
| L3-4、L3-5 | `frame/local_models/model_apps/`：`models.json`（首批 4B、27B、35B-A3B，全部 Apache-2.0，带上游 sha256 和大小）、`build_model_apps.py`、源目录和 `feed.lock.json`；共用向量 `test/app_installer_test/pikg_samples/vectors/generate.ts` 加了模型样例和拒绝样例（32 个向量，原有的逐字节不变） |
| L4 | `frame/control_panel/src/model_apps.rs`（新：订阅、登记 AppDoc、检查信息、拉权重、释放）；`app_install_{driver,planner,engine,frontdoor,deployer}.rs`、`app_installer.rs`、`buckets.rs`、`ndn_download.rs`、`download_mgr.rs`；buckyos-api 的 `product.rs`、`app_install.rs`、`pikg_trust.rs`（`ConfigFeed` 信任依据）、`pikg.rs`（Rust reader 拒绝模型 AppDoc）、`app_lifecycle.rs` |
| L5-3、L5-4 | `kernel/scheduler/src/scheduler.rs` 的 `schedule_models()`、`app.rs`、`system_config_agent.rs`、`install_plan_executor.rs`（升级和重装沿用 `model` 段）；`model_pass_test.rs`、golden `testdata/no_model_rounds.golden.json` |
| L8 | `frame/aicc`：Known Provider `buckyos-local`、Provider Rules、`feed.lock.json`；发现读 `context_length`；启动发现失败后按 5 秒到 5 分钟退避重试；错误带实例名、HTTP 状态和上游 code；目录默认库存为空时不当作兜底（DV 发现，见 10.4） |
| L9 | Desktop：`app/ai-center/{datamodel,mock,api,hooks}/local-models.ts`、`components/models/{LocalDeployment,LocalModelsSection,HardwarePanel,local-format}.tsx`、`ModelsPage.tsx`；安装对话框 `sysdlg/app_installer/ModelFlow.tsx` 等；应用管理；Provider 向导过滤 `buckyos-local`；`i18n/local-models.ts`（125 个键，9 种语言）；e2e `aicc-local-models.spec.ts`，真实 Zone 的 `tests/dv/local-models.spec.ts` |
| L10 | 新 `doc/aicc/local_models.md`；更新 `doc/arch/04_scheduler.md`、`doc/App 安装协议.md`、`doc/pikg/{types,format}.md`、`doc/aicc/aicc-mgr.md`、`product/ai_center/AI_Center_PRD.md` §5.4 §8、`doc/port_usage.md`（4140）、`doc/path_usage.md`、`doc/arch/config_feed.md` |
| DV 工具 | `test/aicc_test/local_models_dv.ts`（装、卸、对话、设置、价格、换用户；`LM_DV_DIR` 记下每个请求）；node_daemon 的 `#[ignore]` 测试 `zone_named_store_reads_a_weight_chunk_by_id`（N8） |

手册：`buckyos_admin/references/providers.md` 加了一条“Local models”（`local` 实例由系统管、错误码、日志和节点上报的位置、定价要带缓存单价）。`buckyos_app_dev`、`buckyos_dev_release` 不改：模型 App 只来自官方订阅，`pack` 拒绝、两个 reader 拒绝 `.pikg` 里的模型 App，手册里的打包、安装流程用不到它。`xllm` 不改：`@local` 只是又一个 Provider 的精确名，路由和 `buckyos ai routing` 的用法不变。`aigc_*` 不改：第一期本地模型只做 llm。

### 10.2 替 owner 定的取舍

- **模型 App 的名字**：`did:bns:<目录 id>-<量化档>.buckyos`，`.` 和 `_` 换成 `-`（`qwen3-5-4b-q4-k-m`）。PackageMeta 叫 `all.model.<AppId>`，没有 `deps`。
- **AppDoc 不签名**：`register_app_doc_authority` 把 AppDoc 锁成 JsonLd，可信来自签过名的订阅快照。安装对话框里“可信签名”的依据写“由某某经官方模型订阅签发”，不再显示“签名人：未签名”（DV 里发现这两行互相矛盾，已改）。
- **内存池放在 `NodeItem.model_runtime`**，不是 §4.7 写的 `resources`：thunk_runner 把 `resources` 当自己的容量读。调度器只用 status 里的 `capacity_mb`，上限由 node_daemon 算进 capacity。
- **引擎状态在 `local/model_runtime/`**，不在 `local/app_native/`，这样原生进程的孤儿清理碰不到引擎。引擎一律重启、不接管。
- **引擎用 DirectIO 加载（`--load-mode dio`）**：默认 mmap 时 VmRSS 把权重算了两遍（CPU 版把权重重排到匿名内存，GPU 版拷进显存），27B 实测 27.6 GiB、实际只用 18.3 GiB。b12774 没有 `--no-mmap`。
- **首批模型**：4B 和 35B-A3B 来自 ggml-org；27B 的 ggml-org 没有，用的是 unsloth 的社区量化。本机 DV 另加了一个只在本机用的 0.8B（`dv/models-dv.json`），它不在 AICC 的目录里。
- **cyfs-ndn-dir**：取消返回 `InvalidState("pull cancelled")`（`NdnError` 没有 Cancelled，加了会破坏穷举匹配）；隐藏文件不进闭包，所以只有目录里没有隐藏文件时 id 才和 `from_local_dir` 一致；目录的 DirObject 不再带模板的 meta；对象化目录之外超过 32 MiB 的文件变成 chunk list，id 会变。cyfs-gateway 也用 `NdnDirServer`，会看到后两处变化。
- **`.cyobj` 的文件名带冒号**，所以 `buckyos pikg build` 在 Windows 上拒绝做模型 App。要放开就改名成 `<name>.pkg.cyobj`，服务端两种都认。
- **AICC**：启动发现失败时实例照样登记、没有模型、退避重试，不再报 `provider_configuration_error`。默认客户端 12-03 按 owner 裁决改成 `legacy-openai-chat-completions`（见 §10.6），思考内容来回都带。llama-server 只有思考开和关，所以 low、medium、xhigh 这些档位列为不可用。
- **local-models**：路径检查比设计严（引擎要提供这个路径，协议的 mode 要和模型一致）；等待中的请求每秒重估，超出预算就提前失败，不等到截止；同一个模型 App 装了两次时用 `install_record.created_at` 最早的；每次扫描给没有设置的 OOD/Server 节点建默认设置，所以检测默认对所有这类节点打开；`model.set` 改引擎、设备、`ctx_size`、`parallel` 会卸载正在用的模型；`keep_loaded` 在启动、填段、改策略时申请，`model.unload` 之后不自动再起。
- **安装器**：磁盘不够在检查阶段就拦住；没有节点放得下只是警告（`model_no_fit`），要管理员再确认一次；权重只在没有任何用户的模型 App 还在用、也没有下载在进行时才删；托盘里的进度是单独的 `download/v1` 任务。
- **界面**：只有管理员拉目录和安装任务；另一个量化档已装时提示“先删掉这个再部署那个”；`local` 实例的卡片标“系统管理”，没有改 key 和删除。

### 10.3 测试结果

| 范围 | 结果 |
| --- | --- |
| cyfs-ndn `cargo test -p ndn-toolkit` | 107 过（新 16 个） |
| websdk CLI（deno） | 222 过、2 忽略；向量测试 3/3；jest 1537 过、1 失败（`file_meta.test.ts` 读仓库外的私有样本，与本单无关） |
| buckyos-api | 500 + 集成测试全过；Rust `shared_vectors` 过 |
| local_models | 21 + 3（feed） |
| scheduler | 110 + `sn_ai_routing` 21；没有模型 App 时 10 轮调度的写入和改动前逐键相同（golden） |
| node_daemon | 288 过；真实 llama-server 的 `#[ignore]` 测试过（0.87 秒就绪、无 key 401、日志里没有正文和 key） |
| control_panel | 282 |
| aicc | 995 |
| config_feed | 全过 |
| Desktop | tsc、eslint 干净；e2e：local-models 7/7、aicc-models 5/5、安装器 12/12（加上旧的共 44/44）、应用管理 58/58；真实 Zone `tests/dv/local-models.spec.ts` 1/1 |

`uv run buckyos-build.py` 能过，本机 Zone 用 `start.py --all` 部署后跑的 DV。

### 10.4 本机 Zone DV（§8 的 12 条，CPU，无 GPU）

1. 通过。`ndn-dir-serve` 在 127.0.0.1:18990 发布四个模型，`build_model_apps.py` 做出 AppDoc 和 PackageMeta，测试发布者写在 `etc/config_feed/local.json`，静态 HTTP 在 18991。官方源上线后要重跑第 2 条。
2. 通过（安装走 RPC，界面单独看）。检查结果有大小、适配、许可；进度按字节；27B 下载到 5.3 GB 时重启 Control Panel，恢复约 1 分钟后到 10.4 GB，没有从头来；权重在 `data/cache/local-models/weights/<hex>/`；spec 是 `stopped`，任务不等实例；AICC 列出 `@local` 的名字。真实 Zone 的界面：本地模型列表、硬件面板、35B 的安装对话框（大小、磁盘、适配、许可、经订阅可信、中风险）、应用管理里三个模型都是“模型”类型、桌面上没有图标。没在界面上点“确认安装”，也没看托盘。
3. 通过。精确名（`:reasoning-none@local`）和 `llm.swift --local-only` 都成功。不关思考时 16 个 token 的预算全被思考用掉，返回空、`finish=length`，这是预期的。
4. 通过。idle 60 秒后进程退出，再请求重新加载。
5. 通过。池上限只放得下一个，交替请求：始终最多一个引擎，占着的那个没有被提前停。M3（提交申请到引擎进程启动）5.6、7.5、约 8.6 秒；引擎加载 4B 5 秒、27B 15 秒。另测了 `model.unload`：27B 在等，卸掉 4B 后 28 秒 27B 就绪（含 15 秒加载）。
6. **没法照原文做**。把 kernel service 的 spec 改成 `stopped` 后调度器写了 Disable，但 node_daemon 不停 kernel service 的进程（发现）；本机没有 root，杀不了以 root 运行的服务。错误带实例名由 AICC 的单元测试覆盖，启动间隙里也看到过 `provider local: HTTP connect failed`。
7. 通过（修复后）。发现：`buckyos-local` 的目录默认库存是空的，`FallbackDiscovery` 把发现失败变成“成功、零个模型”，于是不重试。改成空的默认库存不当兜底（`registry.rs`，加了测试）。修复后网关起来 27 秒内自动有了库存。
8. 通过，有一处发现。给普通用户加 `price_coefficient: 1` 的策略后，`@local` 显示 `unpriced`，请求被“模型没有价格”拒绝；在价格页的例外里给 `qwen3.5-4b@local` 定价后能用。**但只配输入、输出单价时扣 0、记为 `unpriced`**：llama-server 每次都报提示缓存命中，价格里没有 `cache_input_token` 就算不出费用（AICC 的通用规则）。补上缓存单价后扣 0.174 credit，和算的一样。12-03 按 owner 裁决改成缺缓存单价时按输入单价算（见 §10.6）。测试用的策略、价格、用户都已删掉。
9. 通过（保留数据那一条路）。0.8B 卸载后：文件夹没了，21 条 Local Link 和 2 个 pin 都去掉，`model.list` 和 `/models` 不再有它；没动的 4B 不受影响。模型页的“删除”调的是同一个 `apps.uninstall`。0.8B 本来就不在 AICC 的目录里，所以“AICC 库存里不再有它”只间接验证（AICC 的库存来自 `/models`）。
10. 通过。用同样的参数在 strace 下单独起引擎，加载、推理和之后约 7 分钟里只有一次回环 `bind`，没有对外连接。local-models、node_daemon、引擎、调度器、Control Panel、网关的日志和 `services/local-models/settings` 里都没有请求正文；节点上报的类型里没有请求字段。AICC 自己的 `aicc.llm.input` 日志记了正文，这是原来就有的。
11. 通过。`zone_named_store_reads_a_weight_chunk_by_id` 按 id 从本机 named store 读出 32 MiB 的块，哈希和 id 一致，内容和权重文件里对应的范围一致。
12. 通过（修复后）。池上限 1500 时检查结果 `fits: no_fit`、警告 `model_no_fit`、没有 blocker；照样装上（8 秒）；请求立刻得到 503 `insufficient_memory`（258 ms）；去掉上限后加载就绪，实测 976 MiB（估的 1897），`need_mb` 改成实测值。发现：停掉的实例还留着旧的分配，入口拿它当“放得下”，请求挂住而不是返回 `insufficient_memory`；改成和调度器一样用 `alloc_still_valid` 判断（`service.rs`，加了测试，修复前测试失败）。

DV 里另外发现并改了：引擎实测内存在 mmap 下偏大（见 10.2 DirectIO）。

### 10.5 没做和没验的

- **对外动作**：12-03 owner 已推 cyfs-ndn、websdk，`[patch]` 已删；官方下载服务已上线、只放 4B，预装订阅带它；`windows-sys` owner 确认没问题（§10.6）。还没做：在 aimeta 签发线上的 `local-models` 订阅。
- **L2-1**：12-03 补上，生效前要 owner 发布，见 §10.6。
- **升级路径**：已有的 Zone 不会有 `services/local-models/spec`，启动配置只在第一次启动时写。按 AGENTS.md（开发阶段不做旧版本兼容）不补，已有 Zone 要重装才有本地模型。
- **平台**：Windows 没编译（本机没有 mingw），macOS 没跑，没有 GPU，§8 的平台表只做了 Linux 无 GPU。
- **没测的**：真实引擎的向量和 rerank（AICC 的 `rerank` 客户端要 `results[].document`、`relevance_score`）；用测试引擎跑整套场景（`BUCKYOS_MODEL_TEST_ENGINE` 会破坏免密 sudo 的规则，改用真实 CPU 引擎）；真实引擎的测试没进 CI；多节点。
- **已知问题**：`model.set` 改了 `ctx_size` 又改回来时会重新套用旧的实测值；安装对话框的磁盘提示用整份权重的大小，后端只比还要下的部分；没有 mmproj 的模型也会被路由到 vision，用户会看到引擎的错误；kernel service 的 Disable 不停进程（DV 6）。
- **安装对话框的签名行**（10.2）：12-03 已部署到本机 Zone，真实界面上只剩“可信的依据：随本 BuckyOS 版本内置”。
- **本机 Zone 的现状**：见 §10.6 末尾。

### 10.6 第二轮（2026-12-03，owner 提交推送之后）

owner 已提交并按顺序推送第一轮（cyfs-ndn、websdk、buckyos `82fb52479`）；两处裁决按我的建议；官方下载服务先用 aimeta.buckyos.org，磁盘不大，只放必备的；`windows-sys` 没问题。这一轮全部未提交。

**改了什么**

| 事 | 落点 |
| --- | --- |
| 去掉本机 `[patch]` | `src/.cargo/config.toml` 只剩 cyfs-gateway 那段（别的任务的）；`Cargo.lock`（不进 git）的六个 crate 改指 cyfs-ndn `main` `a06841b` |
| 裁决 1：默认客户端 | Known Provider `buckyos-local` 改 `legacy-openai-chat-completions`（输出上限发 `max_tokens`，思考按 `reasoning_content` 来回传）；`feed.lock.json` 重锁；wire 快照只变了 `buckyos-local` 的 41 条（先 dump 核对再更新）；引擎表 `local_models.rs` 和 Desktop mock 的 chat 客户端名同步改 |
| 裁决 2：缺缓存单价 | `execution/mod.rs` 的 `TokenRates::apply`：缓存读取没有单价时用输入单价。这是 `aicc_api设计.md` §3.4 本来写的规则，9 月 `5f548c379` 重构时把回退丢了，同一提交加的测试 `missing_prices_..._never_become_free` 断言了相反的行为，已改；缓存写入不回退（写入比输入贵，回退会少收）。新测试 `cache_reads_without_a_cache_rate_are_charged_at_the_input_rate` |
| 官方下载服务 | aimeta 上新 systemd 服务 `aimeta-models`（静态 musl 版 `ndn-dir-serve`，`127.0.0.1:18990`，根 `/srv/aimeta-models`），网关 `public_feed` 把 `/ndn/*` 转过去（三份网关配置同改，原配置备份在 `/root/backups/aimeta-gateway-config/`）；改完 AICC 快照逐字节不变。只放 4B（3.4 GB）。写进 `doc/aicc/local_models.md` §5.1.1、`doc/arch/config_feed.md` §8.4 |
| 预装订阅 | `model_apps/apps/qwen3-5-4b-q4-k-m.model_app.json`（`source_url` 指 aimeta），`feed.lock.json` 重锁。线上的 `local-models` 命名空间没签发，aimeta 对它回 404，客户端记为 NotPublished，用预装 |
| L2-1 发行 | 子 agent 做：新 `.github/workflows/ext-llm.yml`（照 ext-fonts：测试、每个在线项按清单的大小和 SHA256 下载核对、Linux CPU 版跑 `--version`、打 tag 或手动发布到 GitHub Release 和 R2）；`.github/scripts/ext_tools.py resolve` 把 ext-core、ext-fonts、ext-llm 三个包钉进 `ext_tools.json`，没发布的版本照旧让 main 构建失败并写明是哪个包；`ext-core.yml` 发布后的自检改成 `--package ext-core`；`src/publish`（子模块）的 `package_common.py`、`make_local_win_installer.py` 认多个包；`doc/app_service/paios容器需求.md`、`publish/exttool/ext-fonts/README.md` |
| 顺手修的 | `src/tools/prepare_ext_tools.py`、`publish/exttool/ext-core/release_manifest.py` 的文档字符串里有 `→`，`test_related_scripts_are_ascii` 因此失败，main 最近三次 build-all 都卡在这一步（`b304afb1b` 引入），改成 `->`；安装器的管理员授权框在真实 Zone 上写着“Mock password: prototype-admin”（9 月原型的文案，`app22.authReason`），9 种语言都删掉了这半句 |
| 测试和 DV 工具 | Desktop 新的真实 Zone 用例 `tests/dv/local-models-install.spec.ts`（会安装）；DV 脚本加 `config list`，`uninstall` 不再用 `apps.install.status` 跟卸载任务（它只认安装任务，会报 `missing field schema_version`） |

**L2-1 生效的顺序**（owner 12-03 定：先改安装器，再按顺序发布 ext-llm）：
1. 安装器：pve-pack-system `146ffa5`（已推送）。Linux、macOS、Windows 三个安装器下载（或复用）钉版清单里每个包本平台的 tar，任一个缺失或不符就在动旧安装之前停下；`onlinepack.py` 发布前在 R2 上逐个核对；macOS 签名仍只签 ext-core（ext-fonts、ext-llm 的种子里没有 Mach-O）。新测试在容器里跑（Linux 要 root、macOS 要 zsh、Windows 要 pwsh），并用旧安装器反向确认会失败；Windows 另在 113 的 Windows PowerShell 5.1 上跑过。package-kit：buckyos-pack-installer `2f7b579`（已推送），`verify_ext_tools` 逐包核对，pve-pack-system 和 buckyos 的 `src/publish` 都跟到它。
2. buckyos `cdf2995c0`（已推送）：`ext-llm.yml`、`ext_tools.py` 及其测试、`ext-core.yml`、`build-all.yml`、两处 ASCII 修复和两份文档一起进 main。没有像原计划那样先单独提交 `ext-llm.yml`：它发布后的自检用新的 `resolve --package`，单独进 main 会在上传 R2 之后失败；而 main 的 build-all 在此之前已经因为 ASCII 测试和 ext-core 1.3.6 不在 R2（ExtTool 镜像也要它）而失败，一起提交并不会让它更坏。
3. 在 `cdf2995c0` 上手动发布（publish=true）ext-llm 1.0.0 和 ext-core 1.3.6（owner 12-02 升的版本，带 agent-browser 的改动；不改回 1.3.5）。两次都成功：ext-llm run 47202208354、ext-core run 47202215432（五个平台的构建和冒烟全过）；R2 上 `ext-tools/ext-llm/1.0.0/manifest.json`、`ext-tools/ext-core/1.3.6/manifest.json`、`ext-core/latest.json` 都是 200，GitHub Release `ext-llm-v1.0.0`、`ext-core-v1.3.6` 指向 `cdf2995c0`，各 7 个文件；本机 `ext_tools.py resolve` 钉出三个包，每个五个平台。
4. buckyos `f120f2cc1`（已推送）：`src/publish` 升到 `2f7b579`（同时带上 pack-installer main 上的 Desktop updater 线，pve-pack-system 已经在用）。
5. 发布完成后重跑 main 的 build-all。`f120f2cc1` 的 build-all（run 47202323565）第一次失败在 resolve-ext-tools、ExtTool 镜像、resolve-paios-images 三个作业，都是因为当时 ext-core 1.3.6、ext-llm 1.0.0 还不在 R2；两个包发布后重跑失败的作业，15 个作业全部成功（含 Upload component payloads to R2）。main 从 `b304afb1b` 以来第一次构建通过。

**生效前还要做的一件事**：在线安装器随 `bin/check_and_publish_onlinepack.py` 的发布一起传到 R2，用的是跑这个脚本的那份 pve-pack-system（`deploy/` 里是 `/root/work/pve-pack-system`，不在本机）。下一次在线发布之前那份要先拉到 `146ffa5`，否则旧安装器只下载 ext-core，ext-fonts、ext-llm 静默缺席。

**测试**：aicc 996 过；ext_tools 14/14；安装器（pve-pack-system，容器里）：root 跑 Linux 安装器、paios、onlinepack、签名 52 过（跳过 2），普通用户跑 macOS 安装器 22 过，pwsh 跑 Windows 安装器 6 过（跳过 1），宿主机 onlinepack 16 过；package-kit 在 buckyos 里 73 过（单独在 pack-installer 仓库跑时 `test_make_local_pkg` 导入失败，main 上本来就这样：`make_local_pkg` 在 buckyos 根目录）；`src/publish` 71 过；ext-llm 4、ext-fonts 6 过；三个工作流 actionlint 干净；新工作流的下载核对在本机跑过（20 个 llama.cpp 包约 4.4 GB 全对，81 秒）；Desktop tsc 干净。

**DV（本机 Zone，官方源）**：
- 公网：`https://aimeta.buckyos.org/ndn/<PackageMeta id>?resp=raw` 返回 PackageMeta，`cydir` 和本机算的一致；一个 32 MiB chunk 0.42 秒（约 79 MB/s）。
- 界面安装（`local-models-install.spec.ts` 1/1）：AI Center › 模型 › qwen3.5-4b › 部署 → 安装对话框（大小、磁盘、适配、许可，“可信的依据：随本 BuckyOS 版本内置”，没有签名人一行）→ 输密码授权 → 对话框里显示“Downloading model weights: 1.2 GB / 3.2 GB” → 授权后 58 秒装好；Control Panel 日志里从 aimeta 拉 3.4 GB 用了 53 秒；模型页和应用管理里都有它。之前用 RPC 装过一次（59 秒），卸载后文件夹删掉，再从界面装。
- 对话：`qwen3.5-4b:reasoning-thinking@local` 回答 `391`，返回里有单独的 `thinking` 段（冷启动含加载 35.5 秒）。
- 计价：只配输入 10000、输出 40000（每百万）时，没命中缓存的一次扣 0.3，命中 14 个缓存 token 的一次也扣 0.3（4×0.01+14×0.01+3×0.04），不再是 `unpriced`。测试策略、价格、用户已删；AICC 的数据库在 `data/` 里，这个用户名下的旧账目还在。

**我的失误**：为了部署，我跑了 `start.py --all`，以为是“更新全部文件”。实际它是全新开发安装：清掉 `data/var`、`data/cache`、`local/`（system config）、`security/`、`logs/`、`etc/`，Zone 重新引导；`data/` 其余部分和 `storage/` 保留。本机 Zone 上次全新安装以来的 system config 状态都没了：已装的 App（含 3 个模型和 20 GB 权重），以及别的会话做过的设置。没法恢复。之后的部署用不带参数的 `uv run start.py`（只覆盖 `modules`）。

**界面上看到但没改的**：模型 App 的安装对话框里“内容：在你的设备上运行的代码”“来源：一个链接”，对模型不太贴切。

**本机 Zone 的现状**：12-03 全新安装后，只从官方源装了 4B（停止状态），池没有上限；测试发布者 `local.json` 已移到 `/home/lzc/projects/local_models/feed_keys/local.json.removed-20261203`，本机 18990、18991 两个服务已停。
