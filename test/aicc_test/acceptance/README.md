# AICC acceptance tests

本目录实现 T1/T1.5/T2 的验收基础设施。分层边界如下：

- T1 只验证路由、调度、fallback、任务与系统行为，使用通用确定性 Mock，不把 Provider 专属 wire 字段作为通过证据。
- T1.5 经 Zone Gateway 调用真实 AICC typed method 和 Protocol Adapter，再连接按 Provider 官方资料独立实现的高保真 Mock；它验证请求、正常响应、streaming、异步状态和官方错误，不验证推理语义。
- T2 对每个获准 Provider instance 的全部 active 基础物理模型生成 `ProviderInstance × model × API-Type` 矩阵，每个单元只运行一个最小正确性请求。metadata variant、输入排列、资源表示、文档格式和错误注入不生成 T2 单元。

T2 的模型库存基准来自 Runner 直接调用 `provider_capability_baseline.json` 配置的 Provider 官方目录接口。Provider 没有可用的 API Key 目录、但有明确且当前有效的官方模型文档时，baseline 可使用 `format = frozen` 的固定模型清单，并必须记录 `checked_at` 和未实时确认的 `risk`；Runner 不会在目录失败时自动回退到冻结清单。Runner 先取得这份独立官方库存，再确定本轮每个 Provider instance，对每个选中 instance 调用 `provider.refresh_models` 直到首次成功，之后读取刷新后的 AICC `models.list` 参与双向 diff。不同 Provider 并行刷新；单个 Provider 串行有限重试并指数退避，间隔不小于该 Provider 的 `min_interval_ms`，首次成功后本轮不再主动刷新。最大尝试次数和基础间隔由 `runner.inventory_refresh_max_attempts`、`runner.inventory_refresh_retry_delay_ms` 配置；最终失败会在执行 case 前终止。官方目录抓取失败或为空时不会回退到 AICC inventory。目录请求默认复用本地 TOML 的 Provider 凭据，也可用 `official_catalog_credentials.<provider>.api_token`（或 `AICC_<PROVIDER>_CATALOG_TOKEN`）单独覆盖，凭据不会写入报告；SN 当前目录同时接受 Provider API Key 与 SSO session token；使用 API Key 时复用本地 TOML 的 Provider 凭据即可，需要独立目录身份时再配置覆盖。`provider_credentials.apply_to_aicc_settings` 只控制 Provider API token 是否同时临时注入 AICC，不影响目录认证。

这组测试对应 `test/aicc_test/acceptance/aicc_e2e_test_requirements.md`：

- `preflight.ts`：从规范文档校验 24 个 canonical API，并检查静态 T1 case、T1.5 官方协议契约、Provider 能力基线和 fixture 完整性；不读取 AICC 实现代码或实现 metadata。
- `mock_provider.ts`：T1 使用的通用确定性 Mock。
- `mock_provider_contract.ts`：T1 Mock 的版本化 scenario 与管理接口契约；Mock 实现直接消费该契约，preflight 检查其完整性。
- `provider_protocol_contracts.json`：T1.5 独立协议契约、官方证据 revision、测试用 Provider Profile/模型映射、请求字段类型、正常响应、异步 lifecycle、Provider 专属错误 fixture，以及同一 session `<source provider, source model> x <target provider, target model>` 切换矩阵。Runner 不按模型名或厂商名选择协议分支。
- `t15_mock_provider.ts`：T1.5 高保真 Mock；按所选官方契约严格校验 method、path、认证、content type、必需字段、字段类型、未知字段、provider_state namespace、tool call/result 关系和 streaming/async 事件顺序，并独立记录 submit、poll、result、cancel wire，然后返回对应 Provider 的正常、stream、异步或错误响应。
- `run_t15_gateway.ts`：临时注册目标 Provider instance，用精确模型固定 adapter，经 Gateway 执行 T1.5 并审计 Mock capture；每个运行时可独立调用的 variant 形成独立协议单元，并执行同一对话内跨 Provider/model 切换矩阵。
- `config_feed_fixture_service.ts`：配置订阅（[config_feed](../../../design/arch/config_feed.md)）的发布端。每个测试发布者用 `config-feed keygen` 生成自己的 Ed25519 密钥，在自己的源目录（从仓库复制 `feed.layout.json` 和 `feed.lock.json`，只放本次要发布的文件）里依次 `lock` → `build` → `sign` → `verify`，再由一个普通静态 HTTP 服务按 `<url>/aicc/<channel>/snapshot.jwt`、`<url>/aicc/items/…` 发布；服务记录每个请求的头，用来断言取配置不带任何 Zone 凭据。`config_feed_cases.ts` 生成要发布的配置项，`config_feed_transaction.ts` 负责登记发布者和地址、调用 `metadata_feed.*` / `metadata_items.list`、等待收敛，以及隐藏会遮住发布项的本地覆盖。
- `run_gateway.ts`：经 Zone Gateway 登录真实 AICC；默认只生成 T2 计划，只有显式允许时才调用真实 Provider。
- `provider_capability_baseline.json`：按 Provider 参数化的版本化能力证据基线。
- `logical_entrypoint_baseline.json`：依据冻结逻辑目录契约独立维护的公开逻辑入口基线，显式记录 canonical API type 的默认入口和每个入口声明的 API type；不从 AICC metadata、运行时 inventory 或路径前缀推导。
- `route_exposure_contracts.json`：独立于 AICC metadata 的路由暴露契约。它逐一登记能力基线中的 Provider Profile 和 Model Rule，并把每个 API type 分类为 `logical_routable`、`exact_only`、`excluded` 或 `not_applicable`；缺少分类、未知规则、无理由例外和跨 API logical entrypoint 都会使 preflight 失败。

Preflight 的路由覆盖粒度是 `Provider Profile × Model Rule × API type × Exposure Mode`，而不是“某个 API 在任意 Provider 出现过一次”。契约用 `capability_cells_sha256` 冻结完整 cell 集合，并用 `logical_entrypoint_baseline_revision` 绑定独立逻辑入口基线。`logical_routable` 的 profile 默认值通过 `logical_entrypoint_ref=api_type_default` 引用配置基线，真实例外仍显式写入具体路径；不再允许 `{api_type}` 字符串模板。Preflight 按基线中的 `path -> api_type` 关系做语义校验，T1 再与 `models.list.logical_definitions` 独立对比并验证入口闭环。`exact_only` 必须在契约中显式覆盖并给出原因，运行时按 logical definition 声明的 API type 确认模型没有同 API 的 logical mount；不能因为 metadata 缺少 mount 而自动推断为 exact-only。

WP-01 至 WP-17 的模块单测入口与验收职责保持如下映射；T1/T1.5 只覆盖跨模块集成，不替代这些入口：

| 工作包 | 模块单测入口 | 覆盖边界 |
|---|---|---|
| WP-01 | `cd src && cargo test -p buckyos-api`；`cargo test -p buckyos-api --test aicc_client_test` | Rust canonical DTO、Client/Handler dispatch、序列化与稳定错误映射 |
| WP-01TS | WebSDK 上游的 canonical AICC 测试；本仓依赖 `buckyos/buckyos-websdk` 的 `main` 分支 | TypeScript method/DTO/export 与 Rust contract 对齐；本仓不复制 WebSDK 源码 |
| WP-02 | `cd src && cargo test -p aicc matching` | MatchRule 编译、字段约束、组合与脱敏 trace |
| WP-03 | `cd src && cargo test -p aicc catalog` | catalog 加载、编译、revision、冲突和 snapshot |
| WP-04 | `cd src && cargo test -p aicc model` | model registry、logical directory、variant 与能力交集 |
| WP-05 | `cd src && cargo test -p aicc protocol` | adapter registry、transport、codec limit 与错误边界 |
| WP-06 | `cd src && cargo test -p aicc protocol` | OpenAI Responses、Claude Messages、Gemini Interactions、OpenAI Chat codec |
| WP-07 | `cd src && cargo test -p aicc provider` | Provider core、discovery、inventory、LKGS 与 refresh/stop |
| WP-08 | `cd src && cargo test -p aicc provider::builtin` | 11 家内置 Provider、SN、dialect 和 metadata 装配 |
| WP-09 | `cd src && cargo test -p aicc admission`；`cargo test -p aicc routing` | quota、budget、privacy、trust 与 fail-closed policy |
| WP-10 | `cd src && cargo test -p aicc routing`；`cargo test -p aicc scheduler` | deterministic routing、并发/间隔、公平性、fallback 与 trace |
| WP-11 | `cd src && cargo test -p aicc call` | operation 选择、variant lowering、set/remove 和资源要求 |
| WP-12 | `cd src && cargo test -p aicc execution` | immediate/stream/native task、cancel、幂等、恢复、竞态与 usage completion |
| WP-13 | `cd src && cargo test -p aicc resource` | ResourceRef、权限、MIME、大小、压缩包安全、上传与 artifact |
| WP-14 | `cd src && cargo test -p aicc storage`；`cargo test -p aicc usage` | 原子存储、去重、retention、usage/finance、trace 关联与脱敏 |
| WP-15 | `cd src && cargo test -p aicc runtime`；`cargo test -p aicc metadata` | RuntimeSnapshot 原子发布、settings/metadata seq 收敛和失败保留 |
| WP-16 | `cd src && cargo test -p aicc service`；`cargo test -p buckyos-api` | service 装配、管理 API、RBAC、reload/CAS 与 Client 映射 |
| WP-17A | `cd src/frame/desktop && pnpm run check && pnpm run test:e2e` | AI Center DataModel、Provider Wizard、财务展示与交互 |
| WP-17B | `cd src && cargo test -p workflow` | Workflow typed AICC adapter、任务进度与错误传播 |
| WP-17C | `cd src && cargo test -p llm_context -p agent_tool -p opendan`；`cd src/tools/buckyos-agent && deno test --allow-read lib/aicc_test.ts` | OpenDAN/Jarvis/CLI canonical typed/helper 调用与 TaskMgr 轮询 |
| WP-17D | `cd src && cargo test -p scheduler -p buckyos-api -p aicc` | rootfs/dev settings、首装/重装、locked credential、RBAC 与 reload |

能力基线 schema v3 分别记录 `provider_driver`（公共 RPC 与报告分组）、
`provider_profile_id`、`protocol_adapter_ids` 和 `model_driver_ids`。preflight 会独立校验
canonical api_type 值域、typed method 值域及其显式关联，并检查能力基线与 T1.5
协议契约中的 Profile/Adapter 身份一致；这些身份不会回退成 settings 中的
`provider_driver`。

T1.5 的 `official_variant_rules` 独立记录官方模型、variant 与预期下发参数。
运行时 metadata 展开的每个 variant 都是独立协议单元；缺少官方期望、缺失或多出
variant、没有对应 API contract、实际 wire 参数不一致都会使测试失败。
T1.5 还必须覆盖同一 session 内 `<source provider, source model> x <target provider, target model>` 切换矩阵，用第一轮 source 产生可回放历史，再强制第二轮 target 调用，验证旧 provider_state 按目标 Provider 降级策略处理且 target Mock 严格协议校验通过。当前 runner 对 OpenAI、OpenRouter、Claude 和 Gemini 的 LLM 历史回放单元派生跨 Provider switch case；执行时会保留参与矩阵的临时 Provider instance，同时采集 source 与 target 两轮 mock wire audit。
同 Provider 的原生历史由专项 cell 验证：OpenAI 与 OpenRouter 的 `native-history` 先消费 Mock 第一轮响应中的 typed assistant message，再把该 message 送入第二轮调用，断言完整 Responses output item 无损回放；Gemini `tool-history` 严格关联 `function_call` / `function_result` 的 `call_id`、函数名和顶层顺序；Claude `structured-output` 验证 canonical JSON Schema lowering。
T1.5 对所有会产生 artifact 的 Provider success 单元派生 `task-result-artifact` 回归用例，覆盖 Gemini、OpenAI、Fal、MiniMax 等 Provider 的图片、音频、视频和视觉 artifact 输出。该用例必须经 TaskMgr 读取最终 task result，断言任务进入成功终态、result 中没有 inline `base64` 资源残留，并保留 `named_object` 或 URL 等稳定 artifact 引用。
本轮线上暴露过的中文 tag/topic、Gemini 3 旧 `thinking_budget` 参数和媒体 inline base64 提交 TaskMgr 失败，都必须作为 T1.5 覆盖不足的回归信号写入 manifest 或派生矩阵。

```bash
cd test/aicc_test
pnpm run acceptance:preflight
deno check acceptance/*.ts
pnpm run acceptance:self-test
cp aicc_acceptance.example.toml aicc_acceptance.local.toml
pnpm run acceptance:t1 -- --config aicc_acceptance.local.toml --allow-config-mutation
pnpm run acceptance:t1.5-mock-provider -- --port 18081
AICC_T15_ALLOW_CONFIG_MUTATION=true pnpm run acceptance:t1.5 -- \
  --gateway-url https://test.buckyos.io \
  --mock-base-url http://aicc-reachable-host:18081 \
  --mock-control-url http://127.0.0.1:18081 \
  --public-named-object-base-url https://test.buckyos.io/ndn \
  --provider openai \
  --allow-config-mutation
pnpm run acceptance:gateway -- --config aicc_acceptance.local.toml
```

T1.5 可以用 `--start-local-mock` 启动本机 Mock；只有 AICC 服务也能访问 runner loopback 时才可将其作为 Provider endpoint。`UrlOnly` 输入用例需要通过 `--public-named-object-base-url` 显式传入 Provider 可访问的 Zone HTTPS Named Object 入口；runner 会临时写入该配置并在结束时原样恢复。所有返回 URL artifact 的 success fixture 都使用独立 artifact origin，runner 必须通过 `/kapi/aicc/artifact/open` 下载并验证非空内容，同时 Mock 会拒绝泄漏到跨域下载请求中的 Provider Authorization。独立 artifact origin 默认监听 Provider Mock 端口的下一个端口，单独启动 Mock 时可用 `--artifact-port` 覆盖。配置变更需要环境变量 `AICC_T15_ALLOW_CONFIG_MUTATION=true` 与命令行 `--allow-config-mutation` 同时授权。Runner 创建带 `run_id` 的临时 Provider instance，并在正常结束或异常退出时调用 `provider.delete`，等待运行时 inventory 中该实例消失，再重置 Mock。它顺序执行单元，固定全局和 Provider 并发为 1，并用 `--provider-min-interval-ms` 控制同 Provider 请求间隔。按 Provider 回归使用 `--provider <driver>`；目标重测可以重复传 `--case <case_id>`，未知或超出 Provider 范围的 case 会使执行失败。

T1 的配置订阅用例都经过 `metadata_feed.check_now`，每一步断言 `CheckReport` 里这个地址的结果、`metadata_feed.status`（地址和发布者的来源、已接受快照的 `iat`）、`metadata_items.list`（每项的来源和被遮住的候选）以及收敛（每个可路由 Provider 的 `metadata_applied_seq` 等于 `generation`）。发布者的 DID 带 `run_id`，所以每轮都是新的发布者，不受上一轮高水位影响。用例共用一次准备：第一个被选中的用例启动静态服务、登记测试发布者（信用 200，高于默认官方发布者的 100）和地址、发布并接受 v1；准备失败时其余用例记为 skipped。

| case | 覆盖 |
| --- | --- |
| `t1.config.config_feed.accept_and_route` | v1 修改已有 Model Driver 的逻辑挂载并删除一个模型、同步修改 SN Provider Rules，新增只在订阅里存在的 Provider Rules + Known Provider；在新 profile 上建 Provider 实例，路由到新挂载并真实访问 Mock；再发布 v2（换挂载、恢复模型、改 Known Provider 名称）重复断言。`provider.catalog` 的 `generation` 等于 metadata `generation`；取快照和对象的请求不带凭据 |
| `t1.config.config_feed.mirror_unchanged` | 同一份签名文件夹从第二个地址取到：两个地址都是 `unchanged`，`generation` 不变 |
| `t1.config.config_feed.reject_tampered_and_replayed` | 新快照里一个配置项被改过（ObjId 与内容不符）被拒；把旧的 `snapshot.jwt` 放回去被当作 rollback 拒收；生效配置和发布者高水位都不变 |
| `t1.config.config_feed.reject_untrusted_publisher` | 不在信用表里的发布者（kid 找不到）和信用为 -1 的发布者签的快照都被拒，生效配置不变 |
| `t1.config.config_feed.trust_order` | 第二个测试发布者信用 150，其更新的项被信用 200 的测试发布者遮住（`lower_trust`）。把后者的信用设成 -1 后，下一次拉取选中前者的项（`not_trusted`）。恢复信用后再换回来 |
| `t1.config.config_feed.republish_rollback` | 用旧内容重新 `lock` / `build` / `sign` 发布：拿到新的 `iat`，旧内容重新生效 |
| `t1.config.config_feed.local_override_shadows` | system-config `services/aicc/driver_metadata` 覆盖 `model_driver/openai`：生效项来源是 `local/system_config`，被遮住的候选里有测试发布者（`local_override`）；删掉覆盖后发布的项回来 |

结束时从信用表里去掉测试发布者并再 `check_now` 一次：它们缓存的快照不再参与合成，按原来的订阅和预装版本重新合成，断言没有任何项仍来自测试发布者；清理失败记为 `t1.cleanup.config_feed`。T1.5 的 `t1.5.openai.openai.responses.v1.llm.config-feed` 用同样的方式发布 OpenAI Provider Rules（`gpt-5.6` 下发 `service_tier=default`），确认它来自测试发布者后从真实 Adapter 的捕获请求检查 `service_tier`，用例结束就撤掉发布者并等收敛。

发布者和地址默认写进 AICC 节点的本机测试文件 `$BUCKYOS_ROOT/etc/config_feed/local.json`（只在这个节点生效，不需要 Control Panel 会话；文件里原有的条目保留，结束时恢复原始字节，原来没有就删掉）。`[fixtures].config_feed_settings = "control_panel"`（T1.5 用 `AICC_CONFIG_FEED_SETTINGS=control_panel`）改为经 Control Panel 的 `config_feed.publishers.set` / `config_feed.sources.set` 写 `system/publisher_trust`、`system/config_feed/sources`，每次带上读到的 `version`，结束时写回原来的文档；这条路径需要管理员的 Control Panel 登录。AICC 取的是 `http://<config_feed_public_host>:<端口>/<名字>`：AICC 与 runner 不在同一主机时，把 `config_feed_bind_host` 设成 `0.0.0.0`、`config_feed_public_host` 设成 AICC 能访问的地址（T1.5 用 `AICC_CONFIG_FEED_BIND_HOST`、`AICC_CONFIG_FEED_PUBLIC_HOST`）。`config-feed` 默认用 `cargo run -p config_feed --bin config-feed` 在 `src/` 下运行，已有构建好的二进制时用 `config_feed_bin` / `AICC_CONFIG_FEED_BIN` 指定。

Metadata 按 `(kind, id)` 整份选择；本地两层（system-config 1000、本地目录 900）永远在订阅之上。用例会按发布项的身份隔离这两层的覆盖：本地文件按内容身份识别并重命名为同目录隐藏备份，system-config 的 `services/aicc/driver_metadata` 中移除对应整份文档，保留其他文档；之后 `service.reload_settings`。清理时恢复本地原文件及 system-config 原始字符串并再次刷新；准备阶段失败同样回滚。执行用户需要能读写 `$BUCKYOS_ROOT/etc/config_feed/` 和 `$BUCKYOS_ROOT/etc/aicc/driver_metadata/local` 的相关目录；路径由 `[fixtures].system_root` / `AICC_SYSTEM_ROOT` 定位（默认 `/opt/buckyos`）。发布的配置项都是仓库 `src/frame/aicc/driver_metadata/` 文件的整份拷贝或改写，所以被测 AICC 要用同一棵源码树构建。

`pnpm run acceptance:self-test` 离线覆盖这些部件；设置 `AICC_ACCEPTANCE_CONFIG_FEED_CLI=1` 时还会真正运行 `config-feed`，生成、签名、校验一个发布文件夹并经静态服务读回，以及确认被篡改的文件夹 `verify` 不过。

T1.5 与其它层共用 `schema_version=1` 的 acceptance report，输出到 `<report-dir>/<run-id>/`，包含 `summary.json`、Markdown 摘要、逐 case evidence 和零费用 finance 文件；即使初始化失败，也会记录 runner failure、未执行 manifest 单元和 cleanup 结果。

Gemini 部分按 2026-11-28 核对的官方文档同步到当前协议客户端：

- `gemini.interactions.v1beta` 的 `generation_config.thinking_level_values_by_model` 按 [thinking 文档](https://ai.google.dev/gemini-api/docs/thinking#thinking-levels) 的表逐模型列出允许档位，命中时整份替换 `thinking_level_values`：`gemini-4-neon`、`gemini-4-hydrogen` 是 low/medium/high/xhigh，Gemini 4 Carbon/Argon、3.8 Flash、3.1 Pro 和 2.5 系列是 low/medium/high（都不接受 minimal）。
- Mock 按 Interactions `Content` 联合类型校验 `user_input` / `model_output` 的 content 和 `function_result` 的 result：媒体块的 `type` 必须是 MIME 对应的 image / audio / video / document，字段只能是官方定义的那些（没有 `display_name`），audio 可以带正整数的 `sample_rate`、`channels`。
- Interactions 的错误形态是 `{error:{code:"snake_case",message}}`（[API errors](https://ai.google.dev/gemini-api/docs/api-errors)），用 `google-gemini-interactions` 这组错误 fixture；`embedContent` / `batchEmbedContents` 属于 `gemini-generate-content`，仍是 Google RPC 形态（`google-gemini`）。
- 自定义 Gemini 实例只能用 `gemini-generate-content`（`custom_protocol_adapter_id`），自定义用例只从这个客户端的合同派生；`models.generateContent` 的 LLM 合同还没有写，自定义 Gemini 目前只覆盖向量。

T1.5 契约的 endpoint、header、body、response、stream event、异步状态和错误形态只允许依据 Provider 官方 API 文档、官方 schema/SDK 协议定义和官方错误文档更新。AICC 设计文档只用于确定 typed method、adapter/operation 边界、稳定错误码和 Provider instance 配置，不用于生成 Provider wire 期望。官方资料不明确的协议点不得从 AICC 实现、metadata、日志或旧 Mock 猜测。成功用例同时检查 Provider 响应被映射成对应 canonical typed 输出、usage 和异步 operation 归因；错误用例检查 `provider_start_failed`、Provider 原始错误码摘要和 canonical `retriable`。

真实调用必须通过 `allow_real_model_calls = true` 或命令行 `--allow-real-model-calls` 显式开启，并受调用数、成本和 timeout 上限约束。需要安全审计计划时，`--no-real-model-calls` 可强制覆盖 TOML 中的开启值，仍读取真实 inventory、生成完整 skipped/N/A/基线差异与零成本报告。Provider 返回 `request not allowed` 时记录为 `provider_restricted` 和 `platform_limitation`，不计入 passed、failed 或 skipped。报告会把能力基线不一致、路由/资源/安全断言失败和成功调用后的 usage/trace 归因失败写入结构化 `product_defects`，记录预期、实际结果和证据路径；测试不会修改 AICC/Jarvis 实现。

Runner 会并行执行不同 case/session。`global_concurrency` 控制整轮并发，`provider_concurrency` 和 `provider_min_interval_ms` 是默认 Provider 限制；可通过 `[limits.<provider_driver>]` 单独覆盖。每次 retry 也重新经过同一 Provider 的并发和请求间隔门禁，不会绕过限流。

每轮会生成独立的 `finance.json`、`finance.csv` 和 `finance.md`。账本按 case/attempt 记录 token、request unit、调用前估算和 AICC 返回的 USD cost，并按 Provider、instance、精确模型、API、case 汇总。Provider 未返回费用时会计入“未知费用的估算敞口”，不会记成零成本；并发调用在发出前会先预留预算。

开启真实模型调用后，runner 会先输出 case、最大调用次数和预计成本，再进入 10 秒确认倒计时；输入 `c` 取消，直接回车立即开始，超时视为确认。已经获得人工授权的自动化运行可传 `--yes` 跳过倒计时。`--yes` 只是 runner 的非交互开关，不代表 CodeAgent 已获得运行 T2/T3 的人工授权。

T1 会临时写入带 `run_id` 的 Mock Provider instance，并在 `finally` 中原样恢复整个 `services/aicc/settings`。为避免误改环境，配置文件的 `mock.allow_config_mutation` 与命令行 `--allow-config-mutation` 必须同时开启。AICC 与 Mock 不在同一主机时，`mock.base_url` 必须填写 AICC 服务进程可访问的地址，不能使用 runner 自己的 loopback。

第二租户隔离用例通过 `[auth].other_tenant_session_token` 或 `BUCKYOS_TEST_OTHER_TENANT_SESSION_TOKEN` 参数化，覆盖 task 查询/取消、usage、msg-center 消息、Named Object 和管理方法 RBAC。未配置时这些 case 保留在 manifest 和覆盖报告中并明确记为 `skipped`，不会伪造同租户结果或阻断其他 T1 用例。

T2 会为 OpenAI、Claude、Google Gemini、Fal、MiniMax、OpenRouter、Kimi、GLM、DeepSeek、Doubao、Qwen、TypeSafe 和 SN 生成全部 active 基础物理模型的最小 `ProviderInstance × model × API-Type` 矩阵；是否实际执行由 `--provider`、凭据和真实调用开关共同决定。可用报告中的 `targeted_retest_command`，或重复传入 `--case <case_id>`，只重跑失败单元。没有账号或明确禁止执行的 Provider 仍保留基线和用例，但不应开启真实调用。

普通 `chat.completions.create` 用例显式关闭 AICC 默认附加的 `web_search`，避免把基础聊天错误地限定为必须支持联网搜索；联网搜索作为独立 capability 分支验证。Provider 凭据临时写入后，runner 会等待 system-config 与 AICC runtime settings 收敛，再验证 settings 字节恢复、运行时 inventory、Named Data 和消息资源清理。

T2 的 Named Data 读取默认使用 NDM Proxy。运行环境只提供原生 NDN GET 时，可在 TOML `[fixtures]` 设置 `named_data_read_mode = "ndn"`；runner 使用现有 `cyfs-dir` 服务和测试期 Gateway 路由读取制品，并在结束时移除路由（默认 `/opt/buckyos`，临时 devtest root 可用 `AICC_NDN_GATEWAY_BINARY`、`AICC_NDN_NAMED_STORE_CONFIG`、`AICC_NDN_GATEWAY_CONTROL_URL`、`AICC_NDN_SYSTEM_ROOT` 或 `[fixtures]` 的同名小写字段覆盖）。此选项不改变 Provider 请求，也不补齐 NDM Proxy 删除接口；无法清理的对象仍会如实报告。 临时路由安装后，Gateway 的旧 HTTP 长连接可能仍使用旧路由并返回 403；本地测试可把 `[fixtures].ndn_public_gateway_url` 设置为 `http://localhost:3180`，与 RPC 的 `http://127.0.0.1:3180` 使用不同连接池。该配置仍经过同一个 Gateway，不修改 NDN 实现。

T2 在提供用户名和密码时会提前续期 Gateway 登录，并在服务明确返回 token 过期时重新登录后重发同一请求，保留原 idempotency key；Provider 协议或推理错误不会触发此重发。RPC、任务查询和 NDN 下载使用同一份更新后的登录凭据。仅提供 session token 时无法自动重新登录，应确保其有效期覆盖整轮测试。计划调用数和费用包含按模型/源 API 去重的生成物前置调用。

`agent.computer_use` 使用 `generate_fixtures.py` 生成的 1280×720 截图，其中只有一个蓝色按钮；请求要求单次左键点击，断言坐标位于按钮范围内且需要下一次观察。截图与 viewport 一致，不要求模型输出固定中心像素。该用例依据 [OpenAI computer-use 官方流程](https://developers.openai.com/api/docs/guides/tools-computer-use)：允许协议先请求截图，AICC 最多使用当前输入 observation 完成一次无副作用握手，业务动作白名单不放宽，也不在真实桌面执行点击。调用预算为每个 computer-use 单元最多两次上游请求，费用估算亦按两次预留；AICC usage.request_units 记录实际轮数。

已确认的外部协议缺口可用 `--skip-case '完整case_id=证据与原因'` 显式登记；只能跳过本轮选定的单元，报告保留 `platform_limitation`、零调用和原因，不计为通过。SN 的 Responses 生图和 GPT OCR 使用独立的 `responses.background` NativeTask operation；不支持异步提交或查询时不回退同步协议。背景任务的 T1.5 依据 [Responses background 官方协议](https://developers.openai.com/api/docs/guides/background) 验证提交、查询、结果、取消、失败、超时和过期响应。

需要人工语义复核时，传入 `--capture-artifacts` 将已下载并通过结构校验的制品保存到本轮报告目录的 `artifacts/`，避免远端清理后失去复核依据；不会新增模型调用。该目录只保留本地证据，不能提交 Git，逐 case audit 的 `metadata.local_review_file` 记录本地路径。

进程中断且尚未生成 `summary.md` 时，可用相同配置、目标及预算加 `--resume-run <run-id>` 恢复。必须保留该轮目录；Runner 复用原幂等键、原任务和用量审计时间窗，由 AICC 的请求指纹拒绝内容不一致的重放，不覆盖已有完整报告。调用计数含恢复时的幂等 RPC 重放，不能直接当成新增上游推理次数；新增任务及实际上游请求应通过 TaskMgr 和用量证据核对。恢复不会把 SN 异步缺口改为同步调用。

恢复时先按当前 owner 和原幂等键核对 TaskMgr。已成功任务仅进行幂等回读，不占真实 Provider 的启动间隔；未完成或未创建的任务仍经过完整调度门禁。图生图等前置生成的结果复用只接受带 `kind` 和对应地址字段的 canonical `ResourceRef`，不把 `materialized_artifacts` 中的 `{obj_id, mime}` 清单项当作输入引用。T1.5 与 T2 共用此引用选择规则。

TypeSafe 的 T1.5 依据官方 System One 文档，固定混合 choice/score/noul fixture 在 `fixtures/typesafe-systemone.json`。T2 的 decision cell 先携带题型/容量要求调用 `route.resolve`，再向所选 exact model 发一批三题，验证完整概率、已知标记、优先级和 usage。`--provider typesafe` 只执行当前有限 Jev 物理模型集合；线上调用仍需已配置实例、凭据与明确授权。

OpenRouter Decisions 的独立 wire/catalog/schema fixture 在 `fixtures/openrouter-*`，
证据为 2026-09-25 官方 OpenAPI、教程与完整模型目录。T1.5 使用
`openrouter.decisions.alpha`（`decisions.create`、`/api/alpha/decisions`），同实例仍覆盖
Responses、embedding、rerank。T2 官方抓取校验 Jev dated build 与 alias target；
`typesafe/jev-1.13` 和 `~typesafe/jev-latest` 合并为一个物理调用，未知 Jev 身份及
`jev-router` 不进入 decision 验收范围。目录核验与 mock 通过不代表真实推理通过。

一次 Jev 混合 smoke 使用专用受限验收入口（无 judge、无重试）：

```bash
node --experimental-strip-types acceptance/run_openrouter_decision_smoke.ts --config aicc_acceptance.local.toml
node --experimental-strip-types acceptance/run_openrouter_decision_smoke.ts --config aicc_acceptance.local.toml --execute --allow-config-mutation
```

第一条只刷新、预览和解析路由；第二条须遵守 E2E skill 的本次 T2 授权，最多一次
Provider attempt、60 秒、USD 0.01。它临时将已有实例的 timeout 设为 60 秒，并锁定
实例和预算，请求带 `policy.no_fallback`；结束通过既有 settings transaction 恢复。
凭据读取忽略的 TOML `[auth]`，结果写入忽略的 `reports/openrouter-jev-smoke.json`。
DV 自签名证书需按本地测试证书配置运行环境，不改变生产 HTTP transport。

SN 真实测试按凭据权限分别建立实例：`GLOBAL_OPEN` 与 `US_FULL` 各自读取官方模型目录并形成 T2 矩阵，只在临时测试实例注入对应 key，不修改设备身份动态登录的 `sn-ai-provider-main`。Realtime 仅提供 WebSocket 推理，仍按 `unsupported_canonical_protocol` 排除；旧的 OCR、图片和 Wan 禁用标记不能沿用，必须与当前官方依据及对应 T1.5/T2 用例一起复核。相同物理模型的 Pro/吞吐别名在 T1.5 验证参数，在 T2 按能力基线去重。

Native task 的 TaskMgr 暂时进度上报失败由执行器保持原远端任务继续轮询，不能重新提交模型任务；故障注入单测覆盖可重试及不可重试路径。

T1.5 的 `async_poll_timeout` 验证 runner 等待期限届满时任务仍在运行，并且至少已经发出一次合法的 Provider poll；它不把 runner 等待超时当作 AICC 的失败终态。等待窗口为 15 秒，覆盖 Qwen 默认 5 秒首次轮询及后续轮询。该 case 结束后先删除本轮临时 Provider 并等待旧任务终止，再切换 Mock 场景和重建实例，避免未结束任务读到后续 case 的响应。AICC 自身轮询截止时间的终态、结算和输入释放由执行器单测验证。

跨 Provider 资源回归可在源协议契约声明 `cross_provider_target`，显式指定目标 Provider、contract 和 API。SN 图片源使用已启用的 `gpt-image-2`，向 OpenAI 图片编辑传递稳定资源引用；图片 API 未声明供应商制品 ID 时，不伪造 ID 复用断言。跨渠道用例同时检查源端和目标端的禁用策略，已禁用的 Wan 视频组合继续按策略跳过。

定向验证某个物理模型的所有预设时，可用 `--model <provider-model-id>` 隔离库存；它要求同时指定一个 `--provider` 和明确的 `--case`。Runner 保留选中模型的官方预设契约，并通过临时实例规则排除其他模型，防止其他模型掩盖缺口或阻塞无关的定向回归。未知模型和未知 case 仍会失败。默认参数用途的网关回归以 `server_default_mode` 标记，验证高级配置回读、模型/预设发现、基础模型准入和最终请求不注入思考档位。
