# 本地模型基础设施 TODO

日期：2026-12-02 立项，代码基线 `0623a4b9f`。状态：未实施。owner 已经裁决两轮：Q1–Q14 的原话在 §6.1，N1–N8 的原话在 §6.2，方案已按两轮裁决重做。照第二轮答复展开后新出现的 M1–M8 在 §6.3，每题都写了建议，未答复的按建议实施，并在实施记录里标出。

目标：BuckyOS 自己管理本地模型的运行。系统按节点的硬件带上合适的推理引擎，下载模型权重，在请求到来时加载模型，空闲后退出并让出资源。对 AICC 来说，这一切只是多了一个地址在 `127.0.0.1` 的 Provider。

相关文档：[AI Center PRD](../product/ai_center/AI_Center_PRD.md) §3.7、§5.4、§8；[调度器](../doc/arch/04_scheduler.md)；[配置订阅 config_feed](../doc/arch/config_feed.md)；[个人音色 TODO](aicc-audio-tts-personal-voice-todo.md)（本地 TTS 后端，分支 `feature/qwen3-tts-server`）；[自定义 Provider 自动探测 TODO](aicc-custom-provider-auto-probe-todo.md)；[扩展包跨平台 TODO](opendan-exttools-cross-platform-todo.md)；[PIKG 格式](../doc/pikg/format.md)；[协议客户端清单](../doc/aicc/protocol_clients.md)；[用户策略](../doc/aicc/aicc_user_policy.md)；[路径规则](../doc/path_usage.md)；[端口](../doc/port_usage.md)；[接入系统服务的手册](../harness/SKILLS/buckyos-intergate-service/SKILL.md)。

> 文中的文件位置和行号来自 2026-12-02 的调研，动手前以代码为准。`cyfs-ndn/…` 指同级的 cyfs-ndn 仓库，其余路径在本仓库的 `src/` 下。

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

1. **在平台里，一个权重模型是一个 App，“引擎 + 权重”是它的实例**（N4）。实例落在一个节点上，占那个节点的资源。资源由平台的 `kernel/scheduler` 分配（N1），进程由那个节点的 node_daemon 起停。这个 App 由 `local-models` 按安装清单建：它生成 AppDoc，向调度器提交安装计划，spec 由调度器写（M1）。
2. **每次加载都走一次调度器，资源申请和资源分配分开**（Q1）。申请是把这个 App 的 spec 置为 `running`，spec 里写着要预留多少资源；分配是调度器查那个节点的预留账，够就让实例运行，不够就让它继续挂起。这条起停的路 App 现在就在用，缺的是资源账（§3.2）。
3. **新增一个系统服务** `local-models`，只做两件事：模型管理（清单、安装、设置），推理入口（把请求挂起到实例就绪、数 idle 时间）。它不分配资源，也不起引擎进程。
4. **AICC 只看到一个普通的 Provider。** 新增一个 Known Provider 和一个 `local_inference` 实例 `local`，地址是 `http://127.0.0.1:3180/kapi/local-models/v1`。AICC 不为“本地”加任何专用逻辑，价格也不特殊处理（Q8），只修两处对所有 Provider 都成立的问题（§4.11）。
5. **一个本地模型 = 权重 + 推理引擎**（Q2）。两部分分开下载和升级，用户可以给一个模型换引擎。引擎决定能读哪种权重、能用哪些硬件、用什么协议访问。第一期真实的引擎只有 llama.cpp，用上游的预编译包（§3.3），做成扩展包里的在线项，节点只下载自己用的那一份；按硬件自动选后端，管理员可以改。
6. **权重由我们重新打包成 `cyfile` / `cydir`，用 NDN 的方式下载**（Q5、N3）。官方签名的安装清单用 config_feed 发布在 aimeta（N2），里面钉着权重的 ObjId；chunk 从 owner 之后提供的下载服务按 id 取（N5）。下载按 chunk 校验、可以续传，这个能力加在 `CyfsNdnClient` 里（Q4、N7）。文件落在 cache 分区，同时以 Local Link 登记进节点的 named store（N8）。
7. **按需加载。** 请求到了入口，实例没在运行就提交申请，请求挂起到实例就绪再转发。AICC 和调用方不需要知道模型是冷的。
8. **idle 退出是进程退出。** 每个模型有自己的 idle 退出时间，最少 60 秒，默认 300 秒。到点后入口把 spec 置为 `stopped`，引擎进程退出，预留的资源回到账上。
9. **资源不够就等，不抢**（Q7）。调度器不会为了新模型去停一个正在运行的实例。等不到的请求得到一个写明原因的错误（N6）。
10. **代价。** 调度器和 node_daemon 各是 5 秒一轮，所以每次冷启动在模型加载之外最多多等约 10 秒，idle 退出也要晚这么久才真正让出资源（M3）。改动落在调度器和 node_daemon 这两个核心组件上，回归面比原来的方案大（§9）。
11. **第二个引擎（TTS）放第二期**，方向是同样的“推理引擎 + 权重”（Q11）。

## 2. 场景与不做

场景：

- **S1 有独显的 PC 或 Apple Silicon Mac，单节点 Zone。** 管理员在模型页点“部署”，等下载完成，之后 Agent、AIWorkspace 通过 AICC 用本地模型。这是第一期的主场景。
- **S2 没有 GPU 的小主机。** 用 CPU 引擎跑小模型（4B 级的对话模型、向量模型）。
- **S3 隐私用途。** 带 `local_only` 的请求、个人音色，只能落在本地模型上。
- **S4（第二期）OOD 是小盒子，GPU 在另一台节点上。** 新的结构下它不再需要另一套机制，缺的只是几处限制要放开（§4.13）。

不做：

- **模型商店和付费。** 第一期在模型页直接部署（Q10）；以后做 Store 时复用同一个安装接口。
- **用户自带权重**（任意 Hugging Face 仓库、Zone 里的 GGUF 文件）。权重都是我们官方发布的（Q10）；AICC 目录里没有的模型也会被归入 `unmatched_models`，不能路由（`frame/aicc/src/provider/inventory.rs:1040-1048`）。
- **自己量化、转换权重格式。** 重打包只是把上游文件构造成 `cyfile` / `cydir`，不改字节。
- **把模型做成 .pikg 应用包。** 模型在调度器里是 App，但它不经过软件包的打包和安装流程：清单走 config_feed，权重走 NDN（M1）。
- **训练和微调。**
- **容器里的 GPU 直通。**
- **镜像下载源、可覆盖的下载源。** 权重源的地址写在签过名的清单里；引擎沿用 owner 的 D32（`notepads/agent-runtime-browser-todo.md:104`），只用上游官方地址。
- **自己编译引擎。** 某个平台的上游包确实不能用时再议。
- **抢占。** 不为了给新模型让位置而让别的模型提前退出（Q7）。
- **把实时的显存占用写进调度器的输入。** 调度器只看两样静态的东西：节点的容量，和各个实例声明的预留量。实时占用一直在变，写进去会让调度器每轮都认为状态变了（`doc/arch/04_scheduler.md:153-156`）。
- **改变别的 App 的调度行为。** 预留账只对声明了预留的 spec 生效（M2）。
- **流式。** AICC 统一不流式。入口对响应体原样转发，不为流式做专门的事。

## 3. 现状（2026-12-02 核对）

### 3.1 已有、可以直接用的

| 事项 | 现状 | 位置 |
| --- | --- | --- |
| 安装入口 | 模型页 → 模型详情 → “本地部署”区。目录里标了 `local_deployable` 的模型显示“部署”按钮，按钮恒为禁用，提示“一键部署功能将在后续版本开放” | `frame/desktop/src/app/ai-center/ModelsPage.tsx:262-269`；`datamodel/model-catalog.ts:64` |
| `local_deployable` | 只是一个布尔值，后端没有消费者。目前 8 个，全在 Qwen：`qwen3.8-2.4t-a95b`、`qwen3.8-27b`、`qwen3.6-35b-a3b`、`qwen3.5-397b-a17b`、`qwen3.5-122b-a10b`、`qwen3.5-35b-a3b`、`qwen3.5-27b`、`qwen3.5-4b` | `frame/aicc/src/catalog/schema.rs:136`；`driver_metadata/models/qwen.model.json` |
| App 的起停走调度器 | App 的 spec 在 `users/<owner>/apps/<app_id>/spec`。把它的 `state` 写成 `stopped`，调度器把实例置为挂起，节点上的条目留着，实例仍然绑在原来的节点上；写回 `running`，同一个实例在原节点上恢复运行。Control Panel 的 `apps.start` / `apps.stop` 就是这么做的 | `kernel/scheduler/src/scheduler.rs:886-915、989-1008`；`frame/control_panel/src/app_installer.rs:677-711` |
| App 的 spec 由调度器写 | 调用方提交一份安装计划（`submit_install_plan`），调度器校验后在 `system/app_registry` 里分配名字、主机名和序号，再写 spec 和安装记录。Control Panel 的安装器就是这样提交的 | `kernel/scheduler/src/install_plan_executor.rs:85-176、460-620、963-986`；`frame/control_panel/src/app_install_deployer.rs:58-70` |
| 调度器里的资源字段 | 节点有 `total_memory`、`available_memory`、`total_gpu_memory`、`available_gpu_memory` 和一个通用的 `resources` 表；spec 有 `required_memory`、`required_gpu_mem`；放置前的过滤已经会比较这几项 | `kernel/scheduler/src/scheduler.rs:284-303、360-382、1183-1194` |
| 实例上报 | node_daemon 每 5 秒把实例的状态和端口写到 `services/<AppInstanceId>/instances/<节点>`，90 秒内没更新就算不在了 | `kernel/node_daemon/src/app_mgr.rs:28-75`；`kernel/buckyos-api/src/app_mgr.rs:100-117` |
| node_daemon 管原生进程 | 运行时类型有 `Docker`、`HostScript`、`Agent`、`NativeAgent`、`NativeScript`、`Vm`。两种原生的共用一套进程管理：记录在 `local/app_native/<key>.json`，端口能连上算就绪（宽限 120 秒），失败后 5 到 300 秒退避 | `kernel/node_daemon/src/app_loader.rs:176-190`；`native_app.rs` |
| App 声明的资源要求 | AppDoc 的 `req_capbilities` 可以写 `memory`、`gpu.memory`，只在安装时拿来和目标设备的总量比一次 | `kernel/buckyos-api/src/app_doc.rs:25-27`；`frame/control_panel/src/app_install_planner.rs:326-335` |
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

### 3.2 缺的

平台调度：

| 事项 | 现状 | 位置 |
| --- | --- | --- |
| 资源账 | 调度器不记已经放下的实例占了多少。每个 App 的需求写死成 50 MHz、32 MiB，GPU 需求恒为 0；节点的可用内存取自设备上报的实时值，最多旧 35 秒；判断 spec 有没有变时不比较 GPU 字段。所以过滤里虽然有显存这一项，现在不起作用 | `kernel/scheduler/src/system_config_agent.rs:34-35、55-79、118-121`；`scheduler.rs:935-941` |
| 恢复运行不查资源 | 挂起的实例恢复运行时不过任何过滤，直接置为运行 | `scheduler.rs:989-1008` |
| 放不下会卡住整轮 | 没有节点放得下一个 spec 时，这一轮调度整体作废，什么都不写；每 5 秒重试，别的调度也一起被挡住，直到这个 spec 被改掉 | `scheduler.rs:1109-1117`；`system_config_agent.rs:3234-3240` |
| 能放实例的节点 | 只有 OOD 和 Server 两种节点。带独显的桌面机多半是 Desktop 类型，被排除 | `scheduler.rs:1175-1177` |
| 指定节点 | spec 上没有可用的“放到某个节点”字段。按节点名的亲和只给原生运行的 Agent 用 | `system_config_agent.rs:122`；`scheduler.rs:1197-1201` |
| 立即调度 | 没有。调度器 5 秒一轮，node_daemon 5 秒一轮，都没有被唤醒的入口。node_daemon 一轮里要等所有实例的检查都结束，一个慢的部署会拖住别的 | `system_config_agent.rs:3354`；`kernel/node_daemon/src/node_daemon.rs:1466、1551` |
| 模型没有现成的 App 形态 | App 类型只有系统服务、容器应用、网页、Agent 和几种不起服务的包。AppDoc 要求非系统服务的 App 至少带一个包，包名在 AppId 的名字空间里、版本等于文档版本；安装计划里选中的包必须钉 Package Meta 的 ObjId。AppId 是 App DID 的主机名写法 | `kernel/buckyos-api/src/app_doc.rs:38-50、870-935`；`kernel/scheduler/src/install_plan_executor.rs:136-175`；`kernel/buckyos-api/src/app_identity.rs:6-58` |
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
| `cyfile` / `cydir` 的 id 不稳定 | FileObject 的 id 把 `name`、`create_time`、`last_update_time` 都算进去，而 `cacl_file_object` 用文件的修改时间和本地文件名覆盖它们，同一份字节在两台机器上会得到不同的 id。`cacl_dir_object` 存的是内嵌文件对象的形式，远端取回时按 id 校验不过，要存成“每一项只写 ObjId”的形式 | `cyfs-ndn/src/ndn-toolkit/src/tools.rs:232-383、451-587`；`ndn-lib/src/dirobj.rs:111-136` |
| 发布大文件的工具 | 没有把本地文件做成 Named Data 的命令行，只有库函数。现有的官方大文件（扩展包种子、paios 镜像）走的是普通 HTTPS 加 SHA256 清单 | `cyfs-ndn/src/ndn-toolkit/src/tools.rs`；`src/tools/prepare_ext_tools.py:39` |
| 官方权重源 | 没有。aimeta 现在只发布配置的 JSON；它的 `cyfs-dir` 把每个文件整个算成一个 chunk，Range 请求只认起点，几十 GB 的文件不能那样发。owner 之后提供按 chunk id 取的下载服务（N5） | `cyfs-ndn/src/ndn-toolkit/src/cyfs_ndn_dir_server.rs:982-984、1662-1667` |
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

## 4. 方案

### 4.1 总体

推理请求走的路：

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

安装走的路：

```text
模型页“部署” ─> local-models 的 model.install
   ├─ 按官方签名的安装清单生成 AppDoc，向调度器提交安装计划
   │     调度器建这个 App 的 spec，按容量把实例绑到一个节点
   └─ 那个节点的 node_daemon 部署实例（只下载，不启动）
         引擎：扩展包 ext-llm 的在线项 ─> 上游 Release ─校验 SHA256─> tools/online/<在线项>/
         权重：清单里的 cydir ─> 下载服务 ─按 chunk 取、按 chunk 校验─> cache 分区的文件 + named store 里的 Local Link
```

三个组件各管一段：`local-models` 知道“哪个模型现在要用、空闲了多久”，调度器知道“哪个节点还有多少资源”，node_daemon 知道“这台机器上有什么硬件、进程怎么起”。三者只通过 system-config 里的键交换信息。

### 4.2 名词

| 名词 | 含义 |
| --- | --- |
| 推理引擎（引擎） | 一种推理程序，例如 llama.cpp 的 `llama-server` |
| 后端 | 引擎用哪种加速：`cuda`、`rocm`、`vulkan`、`metal`、`cpu` |
| 引擎构建 | 同一个引擎针对某个平台和后端的一份二进制，例如“llama.cpp × CUDA 13.5 × linux-x86_64” |
| 权重模型 | 一份可以安装的权重，通常是某个模型的一个量化档。它有一个权重格式，决定哪些引擎读得了它 |
| 安装清单 | 一条官方签名的记录，描述一个权重模型：它的 AppId、对应目录里的哪个模型、权重的 ObjId、从哪里取、大约要多少内存 |
| 模型 App | 一个权重模型在平台里的形态：一个 App，有自己的 AppId 和 spec（N4） |
| 实例（模型服务） | 模型 App 的实例：某个节点上的“引擎 + 权重”。运行时是一个引擎进程。原话里的“模型服务”就是它 |
| 内存池 | 记账的单位。一块独立显卡的显存是一个池，系统内存是一个池 |
| 预留 | 一个运行中的实例在各个内存池里占的量。调度器按预留记账，不看实时占用 |
| 资源申请 / 资源分配 | `local-models` 把 spec 置为 `running`；调度器把实例置为运行 |
| 下载服务 | owner 之后提供的 HTTPS 服务，按对象 id 返回内容（N5） |

### 4.3 模型在平台里是什么

N4 的映射，对到现有的平台对象上：

| owner 的说法 | 平台对象 | 谁写 |
| --- | --- | --- |
| 一个权重模型 = 一个 appid | 一个 App：`users/<Zone 所有者>/apps/<AppId>/spec`，App 类型是新增的 `model` | 调度器按安装计划创建；之后 `local-models` 改它的 `state` 和 `model` 段 |
| 引擎 + 权重 = app_instance | 这个 App 的实例：`nodes/<节点>/config` 里 `apps` 的一项 | 调度器 |
| 占用指定 node 的资源 | 实例在那个节点的内存池里的预留 | 调度器算，写在实例的配置里 |
| 实例的实际状态 | `services/<AppInstanceId>/instances/<节点>` | node_daemon |

**模型 App 怎么建**（M1）。App 的 spec 只由调度器写：调用方提交一份安装计划，调度器校验后在 `system/app_registry` 里分配名字和序号，再写 spec（`kernel/scheduler/src/install_plan_executor.rs:85-176、460-620、963-986`）。模型 App 也走这条路，不另开写 spec 的口子：

1. `local-models` 按安装清单生成一份 AppDoc：`app_type` 是 `model`，DID、版本、显示名都取自清单。同一条清单生成的 AppDoc 逐字节相同，所以 ObjId 相同。
2. `local-models` 组一份安装计划提交给调度器（`submit_install_plan`），所有者填 Zone 所有者，`auto_start` 填否，实例数 1。
3. 调度器建 spec。之后“这个模型该不该运行”只由 `local-models` 改 spec 的 `state` 表达，做法和 Control Panel 的 `apps.start` / `apps.stop` 一样。
4. 卸载沿用 App 现有的卸载路径（把 spec 置为 `deleted`，调度器撤掉实例，node_daemon 清理），具体入口在 L0-3 核对。

它不经过 Control Panel 的应用安装器。那条流水线是为 `.pikg` 和按 DID 解析的应用文档做的，信任来自 DID 解析；模型的信任来自 config_feed 的签名，内容也不在 Control Panel 所在的节点下载，而在实例所在的节点下载。

**AppDoc 只当身份用，模型的内容写在 spec 的 `model` 段。** 现在的 AppDoc 要求非系统服务的 App 至少带一个包，包名必须在这个 AppId 的名字空间里，版本必须等于文档版本（`kernel/buckyos-api/src/app_doc.rs:870-935`）；安装计划里选中的每个包还必须钉一个 Package Meta 的 ObjId（`install_plan_executor.rs:136-175`）。权重不是软件包：软件包是一个要解开的归档，权重是一个 `cydir`，要原样落成文件。所以：

- `AppType` 增加 `model`；`AppDoc::validate` 对它不要求包。
- `AppServiceSpec` 增加一个可选的 `model` 段，由 `local-models` 从清单和设置填。它是可变的：预留量会从估算值换成实测值，引擎和设备可以改。

  ```json
  "model": {
    "recipe": { "id": "qwen3-5-4b-q4km", "obj_id": "<清单的 ObjId>" },
    "content": "cydir:<权重目录的 ObjId>",
    "format": "gguf",
    "sources": { "objects": ["https://<…>"], "chunks": ["https://<…>"] },
    "engine": "llama.cpp",
    "node": "<节点名>",
    "device": "auto",
    "need_mb": 3900,
    "ctx_size": 16384,
    "parallel": 1,
    "api_key": "<随机>",
    "requested_at": 0
  }
  ```

  以上是示意，字段在冻结接口时定。`need_mb` 加上 `device`、`node` 就是资源申请的内容；`requested_at` 是 `local-models` 把 `state` 置为 `running` 时写的时间，调度器用它排先后。

- 调度器给实例的配置（`AppServiceInstanceConfig`）增加一个可选的 `model` 段，写分配结果：放在哪些内存池、各预留多少。node_daemon 按它选设备。
- 运行方式：`app_run_mode` 对 `model` 返回原生运行（`kernel/scheduler/src/app.rs:51-64`）；node_daemon 增加一种运行时 `Model`（§4.8）。

**AppId** 是 App DID 的主机名写法，只能有小写字母、数字、`-` 和 `.`（`kernel/buckyos-api/src/app_identity.rs:6-58`）。模型 App 的 AppId 写在清单里，统一放在一个由我们控制的名字空间下，例如 `qwen3-5-4b-q4km.<名字空间>`；名字空间用哪个域名见 M1。

**模型 App 会出现在所有“列出 App”的地方。** 它在注册表里占一个名字、一个主机名和一个序号（序号对应一段端口）。桌面、应用管理、Control Panel 的应用列表要按类型把 `model` 滤掉，模型只在 AI Center 的模型页里管理。哪些地方要改在 L0-3 列全。

**`local-models` 和 node_daemon 之间另外有三个键**，都在 `nodes/<节点>/model_runtime/` 下（名字在冻结接口时定）：

| 键 | 谁写 | 内容 |
| --- | --- | --- |
| `settings` | `local-models` | 这个节点上每个引擎选哪个后端、每个内存池最多给本地模型用多少。这个键存在，表示这个节点启用了本地模型 |
| `status` | node_daemon | 硬件探测的结果：设备、各后端能不能用及原因、选中的引擎构建、每个内存池的容量 |
| `models/<AppId>` | node_daemon | 这个模型在本节点上的情况：下载进度、是否装好、实测内存、最近一次启动的结果和原因 |

调度器只读 `status` 里的内存池容量。先例是扩展包：Control Panel 写 `nodes/<节点>/ext_tools_online/<在线项>`，node_daemon 把进度写在 `nodes/<节点>/ext_tools/<包>`。

### 4.4 `local-models` 服务

- **落点。** crate `src/frame/local_models`，服务名 `local-models`，端口 4140，kapi 路径 `/kapi/local-models`。按 HomeStation 的做法以 `KernelServiceSpec` 接入，实例数 1。
- **它做的事：**
  - 模型管理：订阅安装清单，提供可安装的列表和适配判断，安装和卸载（提交安装计划、跟进度、建 TaskMgr 任务），保存每个模型的设置。
  - 推理入口：校验 key，按模型找到实例，没在运行就提交申请并把请求挂起，就绪后转发；数每个模型的 idle 时间，到点把 spec 置为 `stopped`（§4.9）。
  - 在 AICC 里登记实例 `local`，库存变了就让 AICC 刷新（§4.11）。
- **它不做的事：** 不决定模型放在哪个节点、哪个设备，不记资源账，不起停引擎进程，不下载权重和引擎，不探测硬件。
- **权限**（M4）。它要提交安装计划、改模型 App 的 spec、读实例上报、写 `nodes/<节点>/model_runtime/settings`、写 AICC 的设置。这些合起来和 Control Panel 相当，建议把它放进 `system` 角色，不为它逐条写规则。
- **配置**放在 system-config 的 `services/local-models/settings`，只由本服务的 RPC 修改，改完立即生效：

  ```json
  {
    "schema": "buckyos.local_models.settings.v1",
    "api_key": "<首次启用时随机生成，AICC 用它访问入口>",
    "defaults": { "idle_exit_secs": 300, "start_deadline_secs": 840, "load_timeout_secs": 600 },
    "models": { "<AppId>": { "idle_exit_secs": 600, "load_policy": "on_demand" } }
  }
  ```

  这里只放入口自己用的设置。和资源有关的设置（引擎、设备、上下文长度、并发数）写在模型 App 的 spec 里，因为调度器和节点要读；每个节点的后端和内存池上限写在那个节点的 `model_runtime/settings` 里。
- **不建数据库，也没有只在内存里的真相。** “装了哪些模型”是 system-config 里类型为 `model` 的 App；“哪个在运行”是它们的 spec 和实例状态。服务重启后从这些键恢复：对正在运行的实例，idle 计时从重启那一刻重新开始。引擎进程由 node_daemon 管，本服务崩溃不会留下没人管的进程。
- **目录。** 安装清单的订阅缓存放在服务的数据目录下（`get_data_folder()`，同 AICC，`frame/aicc/src/service/mod.rs:549`），由 config_feed 自己管。权重和引擎都不在本服务的目录里（§4.6、§4.8）。

### 4.5 推理引擎

**一个本地模型由两部分组成：权重和推理引擎**（Q2）。两部分分开下载、分开升级，用户可以在我们支持的引擎里给一个模型换引擎。引擎决定三件事：

- **能读哪种权重。** 每个引擎声明自己能读的权重格式（llama.cpp 是 `gguf`）。安装清单写明权重的格式，“这份权重能用哪些引擎”由两边对出来，不在清单里逐个列引擎。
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

- 启动：`llama-server --model <路径> [--mmproj <路径>] --host 127.0.0.1 --port <分配的端口> --api-key-file <临时文件> --alias <目录里的模型 id> --ctx-size <N> --parallel <N> --device <设备> --offline --no-ui`，向量和重排模型按清单加 `--embedding` / `--rerank`。
- 就绪：`GET /health` 返回 200。加载期间它返回 503，所以不能用“端口能连上”当就绪。
- 停止：先正常终止，10 秒后强杀。
- 日志写到节点的日志目录，按模型分文件、限大小。默认日志级别下不得出现请求正文（验收项）。

**硬件探测在 node_daemon 里做，不依赖 `DeviceInfo`**（它的问题见 §3.2）。节点的 `model_runtime/settings` 存在时才探测，结果写进 `model_runtime/status`。分两级：

1. **不需要引擎的探测。** 读 OS、架构和系统内存；Linux 上读 `/sys/class/drm` 的厂商号和显存；有 `nvidia-smi` 就执行它取驱动版本和显存（执行外部程序，不 `dlopen`，静态 musl 也能用）。据此定候选后端和内存池的初值。自动选择的顺序：NVIDIA → `cuda`（按驱动版本选 12.x 或 13.x 的构建）；Apple Silicon → `metal`；AMD 或 Intel 的 GPU → `vulkan`；都没有 → `cpu`。这一级不下载任何东西，所以“启用本地模型”本身不会让节点去下几百 MB 的引擎。
2. **用引擎验证。** 候选构建下载之后（第一次部署模型时，或管理员在界面上点“检测”时）执行 `llama-server --list-devices`，得到这个后端看到的设备名和显存，同时验证这份二进制在这台机器上能跑。`backend` 是 `auto` 时，候选构建不能用就顺次退到下一个，最后是 `cpu`，每一步的原因都记进 `status`。管理员指定了后端时不退，直接报错。

`status` 里的内存池用和后端无关的名字（`mem`、`gpu0`、`gpu1`……），“内存池对应引擎的哪个设备名”由节点自己记。

**用户选择**（原话“原理上允许用户选择”）有三处：每个模型的引擎（`model.set` 的 `engine`，默认取读得了这份权重的第一个引擎）；每个引擎在某个节点上的后端（`engine.select`，例如 AMD 卡从 `vulkan` 换到 `rocm`，或者强制 `cpu`；AMD 默认 `vulkan`，Q3）；每个模型的设备（`model.set` 的 `device`，默认 `auto`）。

### 4.6 安装清单、权重源与下载

**权重都由我们重新打包，作为 Named Data 发布**（Q5、Q10）。节点不直接从 Hugging Face 之类的上游下载。信任链是：

```text
官方签名的清单快照 ─> 安装清单（钉着 cydir 的 ObjId） ─> cydir ─> 每个文件的 cyfile ─> chunk list ─> 每个 chunk
```

每一步都按 ObjId 校验，所以要信任的是签名人和内容，不是下载地址和传输通道。

**安装清单**是 `local-models` 自己的元数据，不进 AICC 的 `driver_metadata`：AICC 不该知道模型怎么装。它和 AICC 目录靠 `<model_driver>/<模型 id>` 对上。清单用 config_feed 发布（N2），命名空间 `local-models`：源目录 `src/frame/local_models/recipes/`，带 `feed.layout.json` 和 `feed.lock.json`；一份预装版本编进二进制；线上由官方发布者签名，放在 aimeta（N5）。这样加一个模型、换一版权重都不用发系统版本。

**一条清单描述一个权重模型，也就是一个模型 App**（M5）：

```json
{
  "schema_version": 1,
  "recipe_id": "qwen3-5-4b-q4km",
  "app_id": "qwen3-5-4b-q4km.<名字空间>",
  "version": "1.0.0",
  "show_name": "Qwen3.5 4B（Q4_K_M）",
  "model": { "driver": "qwen", "id": "qwen3.5-4b" },
  "variant": "q4_k_m",
  "format": "gguf",
  "mode": "chat",
  "content": "cydir:<权重目录的 ObjId>",
  "size_bytes": 0,
  "files": [ { "role": "model", "name": "<file>.gguf" } ],
  "sources": { "objects": ["https://<…>"], "chunks": ["https://<…>"] },
  "mem_mb": { "base": 3200, "per_1k_ctx": 40 },
  "defaults": { "ctx_size": 16384, "parallel": 1 },
  "license": { "name": "Apache-2.0", "url": "<许可全文的地址>" },
  "upstream": [ { "name": "<file>.gguf", "url": "https://huggingface.co/<org>/<repo>/resolve/<commit>/<file>.gguf", "sha256": "<64 位十六进制>" } ],
  "origin": "上游官方仓库，或社区量化（写明是谁、哪次提交）"
}
```

以上是示意，字段以实施时定的 schema 为准。规则：

- `content` 是权重目录的 `cydir` ObjId（N3）。目录里每个文件是一个 `cyfile`，文件名保留上游的原名（分片 GGUF 靠文件名互相找到）。
- `files` 说明目录里哪个文件是什么角色，至少有 `model` 和 `mmproj`（视觉模型的投影文件）。
- `sources` 只能是 `https`，可以写多个，按顺序试。它在签过名的清单里，管理员不能改，也没有别的地方可以覆盖。`objects` 是取 `cydir`、`cyfile`、chunk list 这些小对象的地址，`chunks` 是取 chunk 的地址；两者可以相同（M7）。
- `upstream` 只是出处记录，节点不访问它。
- 同一个目录模型可以有多条清单（不同量化档），它们是不同的模型 App。一个 Zone 里同一个目录模型只装一条，因为 AICC 一侧的精确模型名是 `<模型 id>@local`，不带量化档（M5）。

**首批清单**（Q9）：从 `qwen3.5-4b` 开始，它在 CPU 上能跑，DV 用它；再加 `qwen3.5-27b` 和 `qwen3.6-35b-a3b`。上游优先取官方仓库的 GGUF，没有时可以取钉了摘要的社区量化，`origin` 里写明来源。每个模型都要实际核对上游仓库、文件、摘要和许可，核对不了的不发布。界面上“可部署”改为“有安装清单”，不再看 AICC 的 `local_deployable`（这个字段先留着不动）。

**重打包就是构造 `cyfile` 和 `cydir`，得到 ObjId**（N3）。不改权重的任何字节，不自己量化。有两处要专门处理，否则同一份上游文件算不出同一个 ObjId（§3.2）：

- `cyfile` 的 id 把 `name`、`create_time`、`last_update_time` 算在内，而现有的 `cacl_file_object` 用本机文件的修改时间和文件名填它们。发布工具要在算 id 之前把这三项换成固定值：`name` 用上游文件名，两个时间用发布输入里写明的同一个值。仓库里已有“先生成、再改字段、再重新算 id”的做法（`kernel/buckyos-api/src/bucket_client.rs:195-201`）。
- `cydir` 要存成“每一项只写 ObjId”的形式。`cacl_dir_object` 存的是内嵌文件对象的形式，那种形式从远端取回后按 id 校验不过。

超过 32 MiB 的文件切成 32 MiB 的 `mix256` chunk，`cyfile` 的 `content` 是一个 chunk list；不超过的是单个 chunk。

**发布工具要新做。** 现在没有把本地文件做成 Named Data 的命令行，只有库函数。工具放在 `src/tools/` 下，做五件事：

1. 读一份发布输入：上游文件的地址和 SHA256、固定的时间值、清单的其它字段。
2. 核对本地文件的 SHA256 和上游一致。
3. 按上面的规则构造 chunk、chunk list、`cyfile`、`cydir`。
4. 把所有对象导出成一个目录，每个对象一个文件，文件名就是它的 ObjId。这个目录放到任何静态 HTTP 服务器后面都能当源用，开发和测试就这样起本机测试源。
5. 输出清单里要填的 `content`、`size_bytes`。

验收：对同一份上游文件在两台机器上各运行一次，得到同一个 `content`。

**下载服务**（N5）。清单放在 aimeta；权重很大，owner 之后提供一个按 chunk id 取内容的下载服务。本单不实现它，只约定客户端依赖的接口，并用本机测试源开发（M7）：

- `GET <前缀>/<ObjId>` 返回这个对象的完整内容。ObjId 用 `类型:十六进制` 的写法（`CyfsNdnClient` 现在就是这样拼地址的）。
- 不要求支持 Range，不要求任何 `cyfs-*` 响应头。客户端自己按 ObjId 校验。
- 不能照搬 aimeta 现在发布配置的做法（`cyfs-dir` 以 `local-link` 模式直接发布一个文件夹）。那样每个文件整个算成一个 chunk，二十几 GB 的文件要全部读完才能校验，中途断了无从续起（§3.2）。

**可续传的下载加在 `CyfsNdnClient` 里**（N7）。在 cyfs-ndn 仓库的 `ndn-toolkit` 里增加“把一个 `cyfile` 或 `cydir` 取到本地路径，登记 Local Link，可以续传”的接口（名字实施时定）。行为：

1. 取 `cydir`，按 id 校验；取其中每个 `cyfile` 和它的 chunk list，逐个校验。
2. 每个文件写到目标目录下的 `<文件名>.part`，先按最终大小预分配。逐块取：每块一个请求，整块读进内存，按 chunk id 校验，通过后写到它自己的偏移处并落盘，再在旁边的进度文件里记下这块已完成。默认 4 块并行。
3. **续传就是跳过已完成的块**（Q4）。再次调用时读进度文件接着取；没取完的那一块重新取，最多重下 32 MiB。进度文件对不上（目标换了、文件大小不对）就从头来。
4. 一个文件的块全部完成后，按 chunk list 把整个文件再校验一遍，通过才改名成正式的文件名。
5. 所有文件就位后，**一次性**为每个 chunk 登记 Local Link，把 `cyfile`、`cydir` 对象存进 named store，并 pin 住 `cydir`。Local Link 只能在文件完整之后登记，原因见 §3.2。
6. 调用方可以给每块设超时、取消、拿到按字节的进度。

要求：

- 现有接口的行为不变，新接口带自己的测试。现在没有任何测试覆盖 `pull_to_local_file*`，这次一并补上。
- `CyfsNdnClient` 的超时管的是包括响应体在内的整个请求，默认 30 秒，取一块 32 MiB 不够用。按块另设，建议 1800 秒。失败的块按 30 秒到 30 分钟退避重试；写了多个源时换下一个。
- 请求不带本 Zone 的任何凭据；代理只认环境变量。
- 它的 future 不是 `Send`，调用方要放在单线程的 LocalSet 上跑（参照 `frame/control_panel/src/ndn_download.rs:26-84`）。
- **跨仓库的顺序。** buckyos 依赖 cyfs-ndn 的 `main` 分支。开发期间用本地的 `[patch]` 指向本机的 cyfs-ndn，不提交这段 patch；cyfs-ndn 的改动合进它的 `main` 之后，buckyos 再 `cargo update`。往 cyfs-ndn 的 `main` 推送是对外的动作，要 owner 确认。

**权重落在哪**（N8）。在实例所在节点的 `$BUCKYOS_ROOT/data/cache/local-models/models/<AppId>/`，保留上游的原文件名。它必须是文件系统上的普通文件，因为引擎按路径打开并做内存映射；它可以重新下载，所以放 cache 分区。按 `doc/path_usage.md` 的要求，这条理由写进持久数据格式的文档。同时它以 Local Link 登记在这个节点的 named store 里，所以别的节点可以按 chunk 从这里取到它，不占第二份磁盘。这是 owner 说的分布式方向的基础：以后可以让节点之间传权重，或者让引擎直接从 named store 读（§4.13）。

**安装的流程：**

1. `model.install`（参数：清单、节点）。`local-models` 先检查：清单有效，同一个目录模型没有装别的量化档，目标节点按容量放得下（§4.7 的同一个函数），磁盘够。然后生成 AppDoc、提交安装计划、建一个 TaskMgr 任务。
2. 调度器建 spec（`state` 是 `stopped`），把实例绑到节点。
3. 节点的 node_daemon 部署实例：确保引擎构建在（没有就请求对应的在线项），下载权重，进度写进 `model_runtime/models/<AppId>`。部署不等于启动，spec 是 `stopped` 也要部署。
4. `local-models` 把这个键里的进度抄进 TaskMgr 任务。装好后调 AICC 的 `provider.refresh_models`。
5. 节点重启、node_daemon 重启后，没完成的下载自动接着下。取消任务等于卸载。
6. `model.uninstall`：先把 spec 置为 `stopped`，再走 App 的卸载。节点上删文件、去掉 Local Link 和 pin。

**适配判断**：`catalog.list` 对每条清单、每个节点给出三档之一。估算内存 = `mem_mb.base + per_1k_ctx × ctx`；清单没写时用“文件大小 × 1.2 + 1 GB”。

| 档 | 条件 | 界面上的话 |
| --- | --- | --- |
| 放得下 | 估算内存不超过某一块 GPU 的内存池容量 | 可以完全在这块 GPU 上运行 |
| 部分在 CPU | 超过显存池的容量，但不超过它加上系统内存池的容量 | 能运行，速度会慢 |
| 放不下 | 两个池加起来也不够 | 这台设备内存不足 |

### 4.7 调度：资源申请与分配

**流程**（Q1、N1）。每次加载都经过平台调度器，分成两步：

- **资源申请**：`local-models` 把模型 App 的 spec 置为 `running`，同时写 `model.requested_at`。要多少资源写在 spec 的 `model` 段里。
- **资源分配**：调度器在自己的下一轮里查实例所在节点的预留账。放得下，就把实例从挂起改成运行，节点配置里这个实例的目标状态变成运行；放不下，实例保持挂起，申请留在那里，以后每一轮再看。
- **释放**：`local-models` 把 spec 置回 `stopped`。调度器把实例置为挂起，它的预留从账上去掉。

这条“改 spec 的 `state` → 调度器改实例状态 → node_daemon 起停”的路是 App 现有的（§3.1）。本单在调度器里补的是下面这些。

**1. 输入。**

- 节点的内存池：读 `nodes/<节点>/model_runtime/status`，每个池一个容量。容量 = 这个池的总量减去留给系统的余量（默认值实施时按实测定，写进文档），再和管理员设的上限取小。它是静态的，只在硬件或设置变了的时候变。放进 `NodeItem.resources`（这张表已经有，目前没人用）。
- 模型 App 的需求：读 spec 的 `model` 段（`need_mb`、`device`、`node`、`requested_at`）。判断 spec 有没有变时要把这一段算进去；现在连 GPU 字段都不比较（§3.2）。
- 不读任何实时占用。

**2. 绑定：选节点和设备，看容量，不看当下有没有空。** 模型 App 建好后就绑定，不等它第一次运行，因为节点要先把权重下载下来。

- 候选节点：spec 指定了 `node` 就只看它；否则是所有启用了本地模型（有 `status`）的可放置节点。
- 在一个节点上怎么放：`device` 是 `auto` 时按“完全放进一块 GPU → 部分在 CPU → 纯 CPU”的顺序，用内存池的容量判断，取第一个放得下的。指定了设备就只看那个设备。这样大模型不会因为 GPU 暂时被占就落到 CPU 上。
- 预留量：完全在 GPU 上，在那块 GPU 的池里预留 `need_mb`；纯 CPU，在系统内存池里预留 `need_mb`；部分在 CPU，占满那块 GPU 的池，余下的记在系统内存池。Apple Silicon 的 GPU 和各种核显用的就是系统内存，它们没有自己的池，只记系统内存池，不能记两遍。
- 结果写在实例的配置里（放在哪些池、各预留多少）。实例初始是挂起状态。
- 哪儿都放不下：不建实例，这一轮照常继续。现在的调度器遇到放不下的 spec 会让整轮作废并一直重试，把别的调度也挡住（§3.2）；对模型 App 要改成跳过（M2）。
- 重新绑定：`need_mb`、`device`、`node` 或内存池容量变了，使现在的放法按容量不再成立时，重新选一次。只在实例挂起时做，不搬正在运行的实例。

**3. 激活：查账。** spec 是 `running`、实例是挂起时：

- 账 = 这个节点上所有运行中的模型实例的预留之和，按池分开。
- 这个实例要用的每个池里“已预留 + 本次预留 ≤ 容量”，就激活；否则保持挂起。现在的代码把挂起的实例恢复运行时不做任何检查（§3.2），这一步是新增的。
- **先来先得。** 同一个池上有多个申请在等时，按 `requested_at` 的先后；排在前面的没激活，后面要用同一个池的也不激活，即使它小、放得下。互不相干的池互不影响。
- **不抢占**（Q7）。调度器不会为了激活一个申请去挂起另一个运行中的实例。能让实例提前退出的只有管理员的 `model.unload`。

**4. 和别的 App 的关系**（M2）。预留账只管声明了预留的 spec，也就是模型 App。别的 App 和服务的放置、起停照旧，它们的内存也不进这本账；模型能用多少由内存池的余量和管理员设的上限来留。

**5. 同一套算术两处用。** “某个节点按容量放不放得下”“现在激活的话账上够不够”“最早什么时候够”这三个判断，`local-models` 也要用：安装前的适配判断，以及入口决定是排队还是立即返回错误（§4.9）。把它写成 buckyos-api 里的一个纯函数，输入是内存池、各模型 App 的 `model` 段和实例状态，调度器和 `local-models` 调同一个函数，避免两边算出不同的结果。

**没改的：** 调度器 5 秒一轮的节奏；只有 OOD 和 Server 节点能放实例；spec 上除了 `model.node` 没有别的指定节点的办法。

**代价**（M3）。从入口提交申请到引擎进程开始启动，要等调度器的一轮和 node_daemon 的一轮，最多约 10 秒，平均约 5 秒，然后才是模型自己的加载时间。idle 退出也一样：账在调度器的下一轮就释放了，进程要再过一轮 node_daemon 才真正退出。

### 4.8 节点上的执行

node_daemon 增加一种运行时 `Model`，实现现有的 `RunItemControl`（部署、启动、停止、查状态；`kernel/node_daemon/src/run_item.rs:22-52`）。进程管理沿用 `native_app.rs`。

- **部署。** 做两件事：确保这个模型的引擎构建已经在本机（没有就请求 `ext-llm` 的在线项，并做 §4.5 的第二级探测）；用 §4.6 的新接口把权重取到 cache 分区并登记进本机的 named store。部署可能要几个小时，所以它在后台任务里做，部署函数立即返回，状态报“部署中”。node_daemon 一轮里要等所有实例的检查都结束（§3.2），不能让下载卡住别的实例。目标状态是停止时也要部署；现有的 `ensure_run_item_state` 在这种情况下会不会部署，在 L0-4 核对。
- **启动。** 按实例配置里的分配选设备，按 spec 的 `model` 段拼参数，端口用调度器给这个 App 分配的端口，key 写进一个只有本用户可读的临时文件。启动函数不等模型加载完。
- **就绪。** 用引擎启动器的就绪判断（llama.cpp 是 `/health` 返回 200），不用“端口能连上”。加载中报“启动中”，不报“已启动”。
- **先停后起。** 同一轮里，一个节点上要停的模型实例先停完，再起要起的。调度器会在同一轮里释放一个实例、激活另一个，两个变化同时到达节点；如果先起后停，两个模型会短暂地同时占着显存。
- **启动失败和崩溃。** 结果和原因写进 `model_runtime/models/<AppId>`。启动失败后不自己反复重启，由入口决定：入口把 spec 置回 `stopped`，资源随之释放（§4.9）。运行中崩溃的，目标状态还是运行，按 `native_app.rs` 现有的退避重启。
- **实测内存。** 实例第一次就绪后，量一次它实际占了多少（就绪前后内存池可用量的差，以及进程的常驻内存），写进 `model_runtime/models/<AppId>`。`local-models` 读到后更新 spec 的 `need_mb`，以后的申请就用实测值。
- **留给引擎的余地。** llama.cpp 的 `--fit` 决定多少层放进显存。调度器只管“这个池里总量够不够”。
- **进程不残留。** 引擎进程由 node_daemon 按 `local/app_native/` 下的记录管理，node_daemon 重启后接管，不重复起。Windows 上用 Job Object，Linux 上用进程组加父进程退出信号；现有的 `native_app.rs` 做到了哪一步在 L0-4 核对。
- **卸载。** 停进程，删权重文件，去掉 Local Link 和 pin，删掉 `model_runtime/models/<AppId>`。引擎构建不删，它属于扩展包。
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

第一期实例和 `local-models` 在同一个节点上（M6），入口直接连 `127.0.0.1:<这个 App 的端口>`。

**资源不够时的规则**（Q7、N6）：

- 占着内存池的每个实例都有一个“最早让出时间”：常驻的是永不；空闲的是“最后一次使用的时间 + 它的 idle 时间”；正在处理请求或正在加载的，不早于“现在 + 它的 idle 时间”。这些只有入口知道，所以“等不等得到”由入口估。
- 永远放不下（模型比内存池的容量还大，或者剩下的都被常驻的模型占着）：立即返回 `insufficient_memory`，不提交申请。
- 最早放得下的时间超出这个请求剩余的时间预算：立即返回 `resource_busy`，带 `Retry-After`，消息里写明是哪些模型占着、预计多久以后让出。不让请求白等十几分钟。
- 其余情况提交申请并等。
- 已加载的模型在别人排队期间照常服务自己的请求，这会让它的 idle 计时清零。所以一个被连续使用的模型会一直占着设备，等它的申请最后以 `resource_busy` 结束。这是“不反复切换”的直接结果，第一期接受。

**idle 退出**（Q6）：

- 每个模型一个计时器。在途数从 1 变成 0 时开始计时，有新请求就清零。到了 `idle_exit_secs`，入口把 spec 置为 `stopped`。
- `idle_exit_secs` 同时是这个模型的最短保留时间。最小 60，`model.set` 收到更小的值直接拒绝，不悄悄改成 60。默认 300。
- `load_policy` 有两个值。`on_demand` 是默认：有请求才加载。`keep_loaded`：装好后入口就提交申请，不做 idle 退出。
- `model.load` / `model.unload` 让管理员手动加载或立即退出。手动加载同样要经过调度器，放不下就按规则等。
- owner 的补充：idle 该多长，取决于资源池有多宽松；完全宽松时可以不退出，用内存换首次响应的速度。第一期仍然到点就退出，因为节点上的显存和内存不只给本地模型用，桌面 PC 上尤其如此。以后改成“到点以后，有申请在等才退出”只是入口里换一条规则（§4.13）。

**时间预算。** AICC 实例的 `timeout_ms`、网关的响应超时、`get_aicc_client()` 的超时都是 900 秒。入口必须早于 900 秒返回一个说得清原因的错误，不让上游超时：

- 一个请求“等资源 + 等调度和节点各一轮 + 等加载 + 等空位”合计最多 `start_deadline_secs`（默认 840 秒）。到点时还在 `waiting` 返回 `resource_busy`；已经在 `starting` 返回 `model_load_timeout`，加载继续。
- 一次加载最多 `load_timeout_secs`（默认 600 秒），从实例被激活算起。超过就判定这次启动失败：入口把 spec 置回 `stopped`，返回 `engine_failed`。
- 启动失败后，入口对这个模型做退避（30 秒起，逐次加倍，最长 10 分钟），退避期内的请求直接返回 `engine_failed` 和上次的原因，不反复提交申请。

### 4.10 对外接口

**推理入口**，路径前缀 `/kapi/local-models/v1`，Bearer 鉴权。入口是一个按模型分发的转发器，不翻译协议：用什么协议访问一个模型，由它的引擎决定（Q2）。

- `GET /models`：入口自己回答，列出已安装的全部模型，不管加载没有。每个模型的 `id` 是目录里的模型 id，另带目录身份、当前的引擎、这个引擎提供的协议客户端和 API 类型、不支持的特性（供 AICC 的发现使用，见 §4.11）。
- 其余路径：引擎说明里写着这个引擎提供哪些路径、从请求的哪里读模型名。入口按模型找到实例，路径和请求体原样转过去。模型当前的引擎不提供这个路径时返回 404 `unsupported_endpoint`。
- llama.cpp 提供 `POST /chat/completions`、`POST /embeddings`、`POST /rerank`。
- 请求体上限 64 MiB。

**管理接口**是 `POST /kapi/local-models` 上的 kRPC，用 BuckyOS 会话鉴权：

| 方法 | 谁能调 | 作用 |
| --- | --- | --- |
| `hardware.get` | 管理员 | 某个节点的设备、显存、驱动版本、内存池容量；各后端能不能用及原因；当前选了哪个。读的是节点的 `status` |
| `engine.list` / `engine.select` | 管理员 | 某个节点上能用的引擎、每个引擎的各个构建及下载状态；给某个引擎选后端（`auto` 或指定一个）；让节点重新检测 |
| `device.set` | 管理员 | 某个节点的一个内存池最多给本地模型用多少 |
| `catalog.list` | 管理员 | 可安装的权重模型，带每个节点上的适配判断、能跑它的引擎、要占的磁盘、许可 |
| `model.install` / `model.uninstall` | 管理员 | 安装或卸载一个模型 App；安装返回 TaskMgr 任务 id |
| `model.list` | 登录用户 | 已安装的模型：安装状态和进度、引擎、所在节点和设备、状态、预留量、最近使用时间、设置；在等资源的还带“在等谁、预计多久” |
| `model.set` | 管理员 | `engine`（换引擎）、`idle_exit_secs`（≥ 60）、`load_policy`、`device`、`ctx_size`、`parallel` |
| `model.load` / `model.unload` | 管理员 | 立即提交申请；立即退出 |

**错误**用 OpenAI 的错误体 `{"error":{"code","message","type"}}`。消息里可以有模型名、设备名、数字，不能有请求正文。

| HTTP | `code` | 什么时候 |
| --- | --- | --- |
| 401 | `invalid_api_key` | key 不对 |
| 404 | `model_not_installed` | 这个模型没装，或还没下载完 |
| 404 | `unsupported_endpoint` | 模型当前的引擎不提供这个路径 |
| 503 | `resource_busy` | 内存池被别的模型占着，在时间预算内等不到。带 `Retry-After`，消息写明谁占着、预计多久让出 |
| 503 | `insufficient_memory` | 永远放不下：模型比内存池的容量大，或者剩下的都被常驻的模型占着 |
| 503 | `model_load_timeout` | 时间预算用完时模型还在加载。加载继续进行，稍后重试可能成功 |
| 502 | `engine_failed` | 引擎起不来、加载超过 `load_timeout_secs`，或中途崩溃。消息带节点报的原因 |

### 4.11 接入 AICC

- **Known Provider** `buckyos-local`：`local_inference`，默认 `base_url` 是 `http://127.0.0.1:3180/kapi/local-models/v1`。它的协议客户端清单就是“我们支持的引擎用到的协议客户端”：第一期默认 `openai-chat-completions`，另挂 `openai-embeddings`；以后每接一个用别的协议的引擎，就在这里加一个（Known Provider 的一个默认客户端加若干 `extra_protocol_adapters`，`frame/aicc/src/catalog/schema.rs:1034`）。配套一份 Provider Rules。改 metadata 后要更新三组快照、两份生成文档，并跑 `config-feed lock`。
- **AICC 一侧仍然是一个实例 `local`**（M8）。N4 的答复讲的是调度器怎么看模型，没有直接谈 AICC；这里是我的延伸：不管 Zone 里有几个模型 App、分布在几个节点上，AICC 只看到一个 Provider，它的 `/models` 列出全部已安装的模型。这符合“AICC 不应该知道模型是怎么装的”。
- **模型标识。** 入口的 `/models` 直接用目录里的模型 id（例如 `qwen3.5-4b`），精确模型名就是 `qwen3.5-4b@local`。量化档和引擎都不进标识，所以换引擎不改变精确模型名，用途表里已经选好的模型不用重选。
- **引擎决定协议，在 AICC 一侧是“模型名对应协议客户端”**（owner 2026-11-27 对 Provider 的第 3 条要求）。入口的 `/models` 给每个模型带上当前引擎的协议客户端。第一期只有 llama.cpp，实例的默认客户端就够用，AICC 不用改。出现“同一种 API 类型、不同协议”的第二个引擎时，才需要让发现结果为单个模型指定协议客户端；现在的 `DiscoveredModel` 没有这个字段，只能在 Provider Rules 里按规则指定（`frame/aicc/src/protocol/binding.rs:117-126`）。先在 L0-1 里把现状核对清楚。
- **实例由 `local-models` 自己登记。** 第一次启用时：生成 key、写进自己的设置、调 `provider.add` 加实例 `local`（`timeout_ms: 900000`）。已存在就不动。登记只在“实例不存在”时做，因为每次 `provider.add` 都会让 AICC 重新探测全部实例。
- **库存刷新。** 模型装好或删掉后调 `provider.refresh_models`。入口常驻，且 `/models` 列的是已安装而不是已加载的模型，所以实例退出不会让 AICC 的库存变空。
- **本地实例的能力和云端的同名模型不一样。** 目录里 `qwen3.5-27b` 写的是 262144 的上下文和 `web_search: true`，本地实例的上下文是配置的 `ctx_size`，也没有联网搜索。不支持的特性由发现结果带上（`DiscoveredModel.unsupported_features`）；上下文长度怎么覆盖要先核对（L0-1）。Qwen 的思考开关在 `llama-server` 上对应什么请求参数，写进 Provider Rules（L0-2）。
- **AICC 侧只修两处通用问题，不加本地专用逻辑：**
  1. 启动时发现失败、又没有“上次可用库存”的实例，现在要等下一次设置重建才恢复。改成定时重试也覆盖它们。
  2. Provider 返回 OpenAI 错误体时，把 `code` 和 `message` 带进 AICC 的错误，并带上实例名。现在只有一句 `provider_error: HTTP request failed`。
- **空库存。** 如果 `provider.add` 不接受空库存（L0-1），就改成第一个模型装好时才登记，不为此改 AICC。
- **价格不做特殊处理**（Q8）。`local` 和别的 Provider 实例一样：管理员在价格页给它配价格，可以是 0，也可以让本地模型同样扣 credit；没配价格时，受策略限制的账号按现有规则被拒绝。`local-models` 不替管理员写任何价格项。
- **个人音色。** `voice.rs` 把音色绑定在“实例名 + 精确模型 + 模型版本 + `base_url` 的主机端口”上。换成本单的实例后这四项都稳定。

### 4.12 界面（Desktop → AI Center → 模型页）

- **部署对话框。** “部署”按钮对有安装清单的模型可用。对话框里：选量化档（每个带大小和适配判断，默认选放得下的最大一档）、要占的磁盘和剩余空间、许可名称和链接、引擎和后端（默认自动，可展开改）。确认后开始下载，卡片和任务中心显示进度，可以取消。
- **本地模型列表。** 每个已安装的模型一行：状态（下载中、未加载、等待资源、加载中、就绪、使用中、出错及原因）、引擎、所在设备、预留的内存、最近使用时间。等待资源时写明在等哪个模型、预计多久。操作：换引擎、idle 退出时间（分钟，最小 1）、是否常驻、立即加载、立即退出、删除（确认时写明会释放多少磁盘）。
- **硬件与引擎。** 一块小面板：识别到的设备和显存、每个内存池最多给本地模型用多少（可改）、能用的引擎、每个引擎当前的后端和各构建的下载状态。后端不可用时写明原因和怎么办，例如“没有找到 NVIDIA 驱动”。
- 文案进现有的全部语言文件。按手机宽度验收：管理员用手机发起部署是正常流程，下载发生在节点上。
- 模型页的 `local` / `deployable` 筛选和徽标沿用，数据来源改为 `local-models` 的 `catalog.list` 和 `model.list`。`local-models` 服务不在时，“部署”保持禁用并说明原因。
- 桌面和应用管理里不出现模型 App（§4.3）。

### 4.13 第二期

动手前各自另出设计。

**多节点。** 目标是 S4：AICC 所在的节点没有 GPU，模型在另一台节点上跑。照 N4 的结构，放置、下载、起停已经是按节点做的，第二期要放开的只有这几处：

1. 不再把模型钉在 `local-models` 所在的节点，`model.node` 留空时由调度器在启用了本地模型的节点里选（M6）。
2. 带独显的桌面机多半是 Desktop 类型的节点，现在不参与放置（`scheduler.rs:1175-1177`）。
3. 入口到别的节点上的引擎怎么连。Agent 已经有 `/kapi/<agent_id>` 经网关转到实例所在节点的做法（`system_config_agent.rs:1316-1330`），模型 App 可以照做，引擎用 `--api-prefix` 配合路径。
4. 权重在 Zone 内传：别的节点已经有了就从它取，不重新走外网。权重已经以 Local Link 登记在 named store 里，节点之间取 chunk 走 `/ndm/proxy/v1`（`frame/nfs_server/src/server.rs:84-87`）。
5. 界面按节点展示硬件和模型。

带设备侧状态的引擎（个人音色）固定在一个节点，不迁移。

**引擎直接从 named store 读权重**（N8 的后半句）。权重已经是 named store 里的对象，以后分布式的 named store 可以让引擎不依赖“本机有一份完整文件”。这要看引擎能不能从文件以外的地方读权重，llama.cpp 现在按路径做内存映射。

**第二个引擎：TTS**（Q11）。方向是同样的“推理引擎 + 权重”：找一个能跑 TTS 权重的通用引擎，权重照 §4.6 发布，尽量不做只服务一个模型的打包服务。`feature/qwen3-tts-server` 分支上的 `src/tools/qwen3_tts_server/` 是“一个 Python 服务包住一个模型库”，按这个方向它是候选之一，不是既定方案。到时要一起定的有：选哪个引擎，Python 引擎怎么打包分发，音色特征这类设备侧的用户数据放哪（不能放 cache 分区），以及 §4.11 里“模型名对应协议客户端”要不要落到发现结果里。

**回收策略随资源池变**（Q6）。资源池宽松时延长保留时间甚至不退出，用内存换首次响应的速度；紧张时才按 `idle_exit_secs` 回收。

**立即调度**（M3）。如果冷启动多等的几秒在实际使用里成了问题，给调度器和 node_daemon 加一个“现在就跑一轮”的入口。

### 4.14 安全、隐私、许可

- 入口和引擎进程都只监听 `127.0.0.1`。跨节点的流量走网关的 RTCP。入口自己校验 key，因为网关的 `permit_check` 只限制 App 调用者。
- 每个模型 App 有自己的引擎 key，由 `local-models` 生成，写在 spec 的 `model` 段里，节点启动引擎时落成临时文件。它的作用是让本机的其它进程不能绕过入口直接用引擎（绕过会让 idle 计时和并发数失真）。能读这个 spec 的身份就能读到它，记在 §9。
- 模型 App 不申请任何权限，不挂载用户数据，不对外暴露主机名。
- 引擎启动时带 `--offline`。DV 用 `strace` 确认推理期间引擎进程没有非回环连接。
- 日志、任务记录、错误消息、system-config 里的状态键都不出现请求正文。
- 引擎包作为在线项由节点从上游取；仍要在扩展包的来源记录里写明上游、版本、许可。
- 权重由我们再分发，所以只发布许可允许再分发的模型，第一期只收 Apache-2.0 和 MIT。许可的名称、全文地址和上游出处写在安装清单里，部署前在界面上显示；发布前逐个核对上游仓库的许可。
- 安装清单的信任来自 config_feed 的信用表（领域 `local-models`，没有单独配置时取 `*`）。本服务不给清单设本地层，管理员不能手工加一条没签名的清单；开发和测试用 config_feed 的本机测试文件，自己签名、自己起源（`doc/arch/config_feed.md` §9）。
- 下载权重的请求不带本 Zone 的任何凭据。
- 第一期不做的隔离记在 §9。

## 5. 与其它 TODO 的关系

- [调度器](../doc/arch/04_scheduler.md)：本单给它加了“按预留记账”和“激活前查账”，只对模型 App 生效。文档要补这一段。
- 应用安装（[PIKG 格式](../doc/pikg/format.md)、Control Panel 的安装器）：模型 App 复用“提交安装计划、由调度器写 spec”这一段，不经过安装器，不做成 `.pikg`。新增的 App 类型 `model` 要在所有按类型分支的地方补上。
- [自定义 Provider 自动探测](aicc-custom-provider-auto-probe-todo.md)：用户自己装的 Ollama、LM Studio、vLLM 仍然走自定义 Provider。本单管的是系统自己装、自己起停的模型。
- [个人音色](aicc-audio-tts-personal-voice-todo.md)：它留下的“打包、谁来启动、API Key 怎么分发”由本单的第二期承接（§4.13）；“本地模型没有价格项”按 Q8 不特殊处理，由管理员在价格页配；DV 发现的第 1、2 条由 §4.11 的通用修复承接。
- [用途路由](aicc-user-centric-routing-todo.md)：AICC 不自动换模型。本地模型等不到资源或内存不足时返回真实错误，备选只来自用途表里手工配置的“不可用时”策略。
- [扩展包跨平台](opendan-exttools-cross-platform-todo.md)：引擎分发复用它的在线项；本单不改扩展包的格式和安装引擎。
- [配置订阅](aicc-config-subscription-todo.md)：安装清单是 config_feed 的第二个使用者，新增命名空间 `local-models`；不改 config_feed 本身。官方源上要多发布一个命名空间，发布流程照 `doc/arch/config_feed.md` §8。
- cyfs-ndn 仓库：`CyfsNdnClient` 增加可续传的下载（§4.6）。应用安装和消息附件以后也用得上。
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
| N3 | “重打包”是否只切块，不改字节，不自己量化？ | 是；清单钉内容的 `clist` | 就是构造cyfile / cydir ,得到objectid | §4.6：清单钉 `cydir` 的 ObjId；发布工具负责让 ObjId 可以重现 |
| N4 | “引擎决定协议”在 AICC 一侧怎么表达：一个实例，还是每种引擎一个实例？ | 一个实例 `local` | 从调度器的角度 一个权重模型 = 1个appid, 推理引擎+权重模型 = app_instance (占用指定node的资源) | §4.3：模型是 App，引擎进程是它的实例；§4.8：实例由 node_daemon 执行。答复没有直接谈 AICC 一侧，见 M8 |
| N5 | 官方权重源放在哪？ | 由运维定 | 可以，配置文件肯定放aimeta，不过权重模型比较大，后续会提交下载服务（提供chunkid get） | §4.6：清单在 aimeta；chunk 从下载服务取，本单只约定接口，见 M7 |
| N6 | 等资源的规则：合计最多 840 秒；预计等不到的立即返回；不做公平性 | 可以 | 按你的建议 | §4.9 |
| N7 | 可续传的下载写在 `local-models` 里，还是加进 `CyfsNdnClient`？ | 先写在本服务里 | CyfsNdnClient | §4.6、L3-2：改 cyfs-ndn 仓库 |
| N8 | 权重落盘仍放 `data/cache/local-models` 吗？ | 放 cache，不进 named store | 放cache,下载放到named store中（有Local Link）.未来这个架构也可以支持分布式化（推理引擎自己从分布式的named store中加权重） | §4.6：文件在 cache 分区，同时以 Local Link 登记进节点的 named store；后半句记在 §4.13 |

### 6.3 第三轮：照第二轮答复展开后的问题

这些是我照着 N1–N8 的答复重做方案时自己做的取舍，owner 还没有确认。未答复的按“我的建议”实施。

| # | 问题 | 我的建议 | 不这样做会怎样 | owner 的答复 |
| --- | --- | --- | --- | --- |
| M1 | 模型 App 怎么建？AppId 用哪个名字空间？ | `local-models` 按签名的清单生成 AppDoc（新类型 `model`，不带包），向调度器提交安装计划，由调度器写 spec；权重的 ObjId 等内容写在 spec 新增的 `model` 段里；不经过 Control Panel 的应用安装器（§4.3）。AppId 形如 `<名字>.<名字空间>`，名字空间请给一个我们控制的域名 | 另一条路是把每个权重模型发布成正式的应用文档，走应用安装器和以后的 Store。那要让安装器会下载 `cydir`、会在实例所在的节点下载，改动大得多 | |
> 发布一个权重模型就相当于发布一个App

| M2 | 调度器里的资源账管多大范围？ | 只管模型 App：只有它们声明预留，只有它们在激活前查账；“放不下的 spec 让整轮调度作废”也只对模型 App 改成跳过。别的 App 的调度不动（§4.7） | 对所有 App 记账是对调度器的整体改造，要给每个现有 App 定预留量，不适合放在本单 | |
> 按建议。安装的时候应该能在必要的时候告诉用户：模型在当前环境没有资源启动
| M3 | 走平台调度器后，每次冷启动要多等调度器和 node_daemon 各一轮，最多约 10 秒；idle 退出也晚这么久才真正让出资源。接受吗？ | 第一期接受，DV 里量出实际数字。成问题再给两边各加一个“现在就跑一轮”的入口（§4.13） | 现在就加等于新增两个唤醒机制，而 idle 默认 300 秒时冷启动并不频繁 | |
> 接受。本来idle就是一种典型的调度控制的资源切换逻辑 ）
| M4 | `local-models` 用什么权限？ | 放进 `system` 角色，和 Control Panel 一样。它要提交安装计划、改模型 App 的 spec、写节点的请求键、写 AICC 的设置（§4.4） | 逐条写规则可以做到权限更小，但规则多、容易漏，漏了表现为功能失灵 | |
> system
| M5 | 量化档怎么对到 App？ | 一条清单 = 一个量化档 = 一个 AppId。一个 Zone 里同一个目录模型只装一个量化档，要换就先卸再装（§4.6） | 允许同一个模型同时装几个量化档，量化档就得进 AICC 的模型名，用途表里会多出几个“同一个模型” | |
> 原则上，如果量化只是为了适配不同的硬件，是可以用subpack机制的，但现在的经验量化会影响效果，应该用不同的appid
| M6 | 第一期模型放在哪个节点？ | 钉在 `local-models` 所在的节点，入口直接连本机的引擎。单节点 Zone 不受影响。多节点放第二期（§4.13） | 现在就放开，要同时做跨节点连引擎、Desktop 类型节点的放置、按节点的界面 | |
> beta2.2 只有1个节点，标准做法是调度器看哪个节点有资源且不排斥就可以用
| M7 | 下载服务的接口怎么约定？ | `GET <前缀>/<ObjId>`，ObjId 写成 `类型:十六进制`，返回完整内容，不要求 Range 和专门的响应头。清单里分开写两类地址：小对象（`cydir`、`cyfile`、chunk list）的和 chunk 的，两者可以相同。请确认下载服务提供的是不是这个形式，以及小对象放下载服务还是放 aimeta | 接口不一致时，客户端做好了也取不到官方源的内容。本单先对着本机测试源开发 | |
> 看cyfs-ndn-dir的支持
| M8 | AICC 一侧还是一个实例 `local` 吗？ | 是。不管有几个模型 App、在几个节点上，AICC 只看到一个 Provider（§4.11） | 每个模型 App 一个 AICC 实例的话，AICC 的实例表会随安装和卸载变，每次变都要重新探测全部实例 | |
> 是，local这里是local-network了~ 
## 7. 任务

建议的做法：先做 L0，再冻结下面这些接口，然后按包并行。

冻结的接口：`local-models` 的设置 schema；安装清单 schema；spec 的 `model` 段和实例配置的 `model` 段；`nodes/<节点>/model_runtime/` 下三个键的格式；kRPC 的请求和响应；入口的错误码；引擎说明表和引擎启动器 trait；“绑定、查账、最早可用时间”那个纯函数的签名；`CyfsNdnClient` 新接口的签名。

各包怎么脱开依赖：L4 和 L6 对着纯函数和假的控制面开发；L5 用测试引擎，不依赖真引擎；L3 对着本机起的测试源，不等官方下载服务；L8 对着 mock。

**发布前置。** 有三件事不在本仓库的代码里，要 owner 或运维来做：

1. 下载服务上线，并放上首批权重（N5、M7）。
2. 在官方订阅源上发布 `local-models` 命名空间。
3. cyfs-ndn 的改动合进它的 `main`（§4.6）。

缺了前两件，功能在本机测试源上能跑通，但产品里点“部署”下不到东西。缺了第三件，buckyos 这边不能提交。

### L0 核对（先做，结论写回 §3）

- [ ] **L0-1** AICC：`provider.add` 接受空库存吗；`standard-models` 发现遇到“id 恰好等于目录模型 id”时的匹配结果，它读不读身份和不支持的特性；一个实例挂了多个协议客户端时怎么给一个模型选客户端（`frame/aicc/src/protocol/binding.rs`）；目录里的 `max_context_tokens` 在路由和请求构造里怎么用，本地实例上下文更小，应该在哪一层覆盖。
- [ ] **L0-2** 用真实的 Qwen GGUF 实测：思考开关、工具调用、JSON Schema、图片输入在 `llama-server` 上各对应什么请求参数，哪些不支持。
- [ ] **L0-3** App 模型：提交一份安装计划最少要填什么（`validate_plan` 的每一条、解析快照怎么填、指纹怎么算），谁有权提交；`AppDoc::validate` 和别的校验对 `model` 类型要放宽哪些；注册表给每个 App 分配了什么；spec 以 `stopped` 创建时调度器会不会建实例；卸载走哪个入口、谁把 spec 置为 `deleted`、注册表何时释放；所有列出 App 或按 App 类型分支的地方（桌面、应用管理、Control Panel、网关配置的生成、RBAC 的生成）遇到 `model` 会怎样；`local-models` 和调度器都会写同一个 spec，怎样用带版本的写避免互相覆盖。
- [ ] **L0-4** node_daemon：`ensure_run_item_state` 在目标是停止、实例还没部署时做什么；部署函数长时间不返回时现在怎么处理；`native_app.rs` 的进程记录、就绪判断、退避、node_daemon 退出后子进程的去向（Linux 和 Windows）；node_daemon 里拿本机 named store 的写法；它为自己请求在线项的最小路径；原生进程怎么找到 `tools/online/<在线项>`（参照 `frame/opendan/src/browser/process.rs:58-111`）；在线项换版本时旧文件正被引擎进程占用会怎样，尤其是 Windows。
- [ ] **L0-5** 调度器：App 的 `ServiceSpec` 在哪里生成，`is_spec_changed` 比较什么；`NodeItem.resources` 的现状；实例从挂起恢复运行的代码路径；“放不下就作废整轮”的代码路径；端口怎么分配给 App，模型 App 要不要在 `spec_config` 里声明端口；调度器多读一个 `model_runtime/status` 会不会让它每轮都认为状态变了。
- [ ] **L0-6** 上游包的内容：Linux 的 `cudart-llama-*` 里有没有引擎本体；CUDA 12.x / 13.x 各自要求的最低驱动版本；macOS arm64 构建的最低系统版本；`ubuntu-*` 构建要求的 glibc 版本；ROCm 构建要不要另装运行库；`--list-devices` 的输出格式。
- [ ] **L0-7** 不靠引擎的硬件探测在各平台能拿到什么：Linux 上 `/sys/class/drm` 里的显存、`nvidia-smi` 的输出；macOS 的统一内存；Windows 上的做法。静态 musl 构建的 node_daemon 能不能执行这些外部程序。
- [ ] **L0-8** NDN：ObjId 在 URL 路径里的写法；对方是不发 `cyfs-*` 响应头的静态服务器时能不能取；给每个请求单独设超时的写法；named store 登记和删除 Local Link、pin 和取消 pin 的接口；`cacl_file_object` 生成后改字段、重新算 id 的写法；`cydir` 的两种存法；cyfs-ndn 本地 `[patch]` 的写法。
- [ ] **L0-9** config_feed 的第二个使用者：`FeedConsumer` 的最小实现；清单目录的 `feed.layout.json` 怎么写；官方源还没发布这个命名空间时，客户端是不是按 `not_published` 处理、不报错（订阅源列表是所有使用者共用的）。
- [ ] **L0-10** TaskMgr：自定义任务 schema 加 `system_notify = progress` 的最小写法（参照 `frame/control_panel/src/download_mgr.rs:428-469`）。

### L1 `local-models` 服务骨架

- [ ] **L1-1** 新 crate 并接入系统：workspace、`bucky_project.yaml`、buckyos-api 的常量和 client、`system_config_builder.rs`、`rbac_config.rs`（M4）、三份停止脚本、`doc/port_usage.md`。
- [ ] **L1-2** 设置的读写、kRPC 骨架、两种鉴权（会话、Bearer key）。
- [ ] **L1-3** buckyos-api 里的引擎说明表（§4.5）。

### L2 引擎与硬件（node_daemon 一侧）

- [ ] **L2-1** 扩展包 `ext-llm`：清单和各平台的在线项（地址、SHA256、字节数全部实际下载核对），`pikg doctor` 通过，随系统预装并默认启用，来源和许可记录。
- [ ] **L2-2** 引擎启动器 trait 和 llama.cpp 启动器。验收：能起、能判就绪、能停；node_daemon 被强杀后引擎进程不残留、重启后不重复起；默认日志里没有请求正文。
- [ ] **L2-3** 两级硬件探测和后端选择；读 `model_runtime/settings`，写 `model_runtime/status`。
- [ ] **L2-4** 测试引擎：一个小程序，可以设定启动耗时、声称占用的内存、处理耗时，可以指定在启动时或处理中崩溃。它作为第二种引擎登记，读同一种权重格式，提供一个和 llama.cpp 不同的路径，用来验证换引擎。只在测试构建里登记，不进发布包。

### L3 安装清单、权重与下载

- [ ] **L3-1** 清单的 schema 和校验；接入 config_feed：预装版本、订阅、`validate_item`、锁文件检查进 cargo test。
- [ ] **L3-2** cyfs-ndn：`CyfsNdnClient` 的可续传下载和它的测试（§4.6）。验收：下载中断网再恢复能接着下；进程被杀再启动能接着下，已完成的块不重取；某一块内容不对时丢弃并重取；文件整体校验不过就不改名、不登记；完成后本机 named store 能按 chunk id 读到内容，`cydir` 能按 id 取到；现有接口的测试全过。
- [ ] **L3-3** 发布工具（§4.6）。验收：对同一份上游文件运行两次（换一个目录、改掉文件的修改时间）得到同一个 `content`；导出的目录放到本机起的静态服务器上，能被 L3-2 取回并通过校验。
- [ ] **L3-4** 首批权重（Q9）：核对上游和许可，用 L3-3 做出产物，写清单。做到“产物和清单在本机测试源上验证通过”为止；发布到官方下载服务、签发官方的 `local-models` 命名空间是对外的动作，要 owner 确认后再做。

### L4 平台调度

- [ ] **L4-1** `AppType` 的 `model`、AppDoc 的校验、spec 的 `model` 段、实例配置的 `model` 段、`app_run_mode`；L0-3 列出的所有按类型分支的地方。
- [ ] **L4-2** buckyos-api 里的纯函数：按容量绑定、查账激活、最早可用时间（§4.7）。单元测试覆盖 §8 列的每条规则。
- [ ] **L4-3** 调度器接入：读内存池和 `model` 段；绑定和重新绑定；激活前查账；先来先得；放不下时跳过；变化检测。
- [ ] **L4-4** 回归：现有的调度器测试全过；系统里没有模型 App 时，调度器写出的结果和改动前完全相同（加一个对比测试）。

### L5 节点执行

- [ ] **L5-1** 运行时 `Model`：后台部署（引擎在线项、权重下载、进度、重启后续传）、启动、就绪判断、停止、状态。
- [ ] **L5-2** 先停后起；启动失败和崩溃的上报；实测内存；`model_runtime/models/<AppId>`。
- [ ] **L5-3** 卸载时的清理。
- [ ] **L5-4** 回归：现有 App 和 Agent 的部署、起停不受影响；一个模型在下载时，别的实例照常起停。

### L6 入口与模型管理

- [ ] **L6-1** 安装和卸载：生成 AppDoc、提交安装计划、把节点的进度抄进 TaskMgr 任务、取消。
- [ ] **L6-2** `catalog.list` 和适配判断；`hardware.get`、`engine.list`、`engine.select`、`device.set`。
- [ ] **L6-3** 入口：按 `model` 分发、按引擎说明里的路径转发、等待期间挂起、同一模型的并发请求共用一条申请、响应体流式转发、multipart、每个模型的并发槽。
- [ ] **L6-4** 等待规则、时间预算、启动失败后的退避、错误码（§4.9、§4.10）。
- [ ] **L6-5** idle 退出（拒绝小于 60 的值）；`keep_loaded`；`model.load`、`model.unload`、`model.set`（含换引擎）、`model.list`；服务重启后从 system-config 恢复；实测内存写回 spec。

### L7 接入 AICC

- [ ] **L7-1** Known Provider、Provider Rules，以及 L0-1 定下来的发现方式；更新快照、生成文档、`feed.lock.json`。
- [ ] **L7-2** 实例登记：key、`timeout_ms`。重复启动不重复登记。
- [ ] **L7-3** 安装、卸载、换引擎后的库存刷新。
- [ ] **L7-4** AICC 的通用修复（§4.11 的两处）。
- [ ] **L7-5** 本地实例的能力覆盖（按 L0-1、L0-2 的结论）。

### L8 界面

- [ ] **L8-1** 部署对话框。
- [ ] **L8-2** 本地模型列表和设置，含换引擎、下载进度、等待资源的状态。
- [ ] **L8-3** 硬件与引擎面板。
- [ ] **L8-4** datamodel、mock、全部语言文件、e2e。
- [ ] **L8-5** 桌面、应用管理等列表里滤掉模型 App。

### L9 文档

- [ ] **L9-1** 新文档 `doc/aicc/local_models.md`：架构、模型 App 的 spec、各个键的格式、目录和持久数据格式、接口、错误码、等待规则、怎样加一个引擎、怎样发布一个模型的权重和清单。
- [ ] **L9-2** 更新 `doc/arch/04_scheduler.md`（预留账、激活前查账），AI Center PRD §5.4、§8，`doc/aicc/aicc-mgr.md`，`doc/port_usage.md`，`doc/path_usage.md`，`doc/arch/config_feed.md`（新增的命名空间）。
- [ ] **L9-3** 实施记录写在本文末尾：落点、替 owner 定的取舍、偏差和没做的、测试结果。

### 第二期

多节点、引擎直接从 named store 读权重、第二个引擎（TTS）、随资源池变的回收策略、立即调度，只有方向（§4.13），动手前另出设计。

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

**调度器测试：** 上面的规则在调度器的一轮里产生正确的实例状态和节点配置；有一个哪儿都放不下的模型 App 时，别的 spec 照常调度；没有模型 App 时结果和改动前相同（L4-4）。

**cyfs-ndn 测试：** L3-2 的验收项，对着测试里起的源。

**node_daemon 测试（测试引擎，不需要 GPU）：** 部署在后台进行，不阻塞别的实例；目标是停止时也会部署；启动后在引擎就绪前不报“已启动”；同一轮里先停后起；启动时崩溃会上报原因、不反复重启；node_daemon 被强杀后重启，引擎进程被接管；卸载后文件、Local Link、pin 都清掉。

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

**整体（本机 Zone，测试引擎）：** 调度器、node_daemon、`local-models` 一起跑上面的主要场景：安装 → 冷启动 → idle 退出 → 两个模型争一个池 → `model.unload` 后另一个加载 → 卸载。量出从提交申请到引擎进程启动的时间（M3）。

**真实引擎（CPU）：** 用一个很小的 GGUF 模型跑通对话和向量，进 CI 的可选任务。

**清单：** 没签名的、签名人不在信用表里的清单不生效；断网时预装版本可用。

**本机 Zone DV（经 AICC，脚本放 `test/aicc_test/`）：**

1. 用发布工具把 `qwen3.5-4b` 的权重导出到本机起的测试源，清单用 config_feed 的本机测试文件接入。官方下载服务上线后，改用官方源把第 2 步重跑一遍。
2. 模型页部署 `qwen3.5-4b`，看到进度；中途重启一次 node_daemon，下载接着进行。完成后模型出现在本地列表里，AICC 的 `models.list` 里出现 `qwen3.5-4b@local`；桌面的应用列表里没有它。
3. 用精确模型和用途两种方式各发一次对话请求，第一次触发加载。带 `local_only` 的请求成功。
4. 把 idle 时间设成 1 分钟，1 分钟后进程退出、内存归还；再发请求能重新加载。
5. 再装一个模型，把内存池上限调到只放得下一个：交替请求两个模型，后一个等前一个到点退出后才加载，期间前一个没有被提前退出，两个引擎进程没有同时存在。
6. 停掉 `local-models`：请求返回带实例名的真实错误，没有换到别的 Provider；引擎进程仍由 node_daemon 管着。
7. AICC 先启动、`local-models` 后启动，不用手工操作就能用（验证 §4.11 的第 1 处修复）。
8. 价格（Q8）：没配价格时，受策略限制的账号被“未定价”拒绝；管理员在价格页给 `local` 配上价格以后可以用，并按价格扣 credit。现有的价格页如果配不了，记为发现，不在本单里做特殊处理。
9. 卸载模型后磁盘释放，named store 里的登记去掉，AICC 库存里不再有它。
10. `strace` 下确认推理期间引擎进程没有非回环连接；日志、任务记录和状态键里没有请求正文。
11. 本机 named store 能按 chunk id 读出权重的内容（N8）。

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

- **改的是调度器和 node_daemon。** 这两个组件出错影响所有服务和应用。对策是 M2 的范围限制、L4-4 和 L5-4 的回归，以及“没有模型 App 时行为不变”的对比测试。
- **新的 App 类型会碰到所有按类型分支的代码。** 漏掉一处，模型 App 可能出现在桌面上、被当成容器应用去拉镜像，或者让某个列表报错。L0-3 要把这些地方列全。
- **冷启动多等几秒**（M3）。加上模型自己的加载时间，第一次请求可能要几十秒。
- **记账用的是预留量，不是实际占用。** 别的进程（桌面程序、别的 App）占掉显存或内存时，账上够、实际不够。对策是内存池留余量、管理员可以调上限、引擎的 `--fit` 兜底；估少了仍可能让机器换页或被系统杀进程。
- **下载服务和官方清单还不存在**（发布前置）。下载服务的接口如果和 M7 的约定不同，客户端要跟着改。
- **`cyfile` / `cydir` 的 ObjId 要能重现。** 发布工具算错或者以后换了算法，已经发布的清单就对不上内容。验收里专门有一条。
- **续传是新写的，而且写在 cyfs-ndn 里。** 它是下载里最容易出错的一段，靠“文件取完后整体再校验一遍”兜底。改动要先合进 cyfs-ndn 的 `main`，两个仓库的提交有先后。
- **下载的粒度是 32 MiB。** 很慢的网络上一块可能取不完就超时，然后反复重取。每块 1800 秒的超时相当于要求不低于约 19 KB/s。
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
