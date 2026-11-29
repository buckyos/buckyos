# AICC 新模型适配维护角色与支持状态

本文用于回答一个具体运维问题：当某个模型厂商上线新模型，或者市场上出现新的有竞争力模型厂商时，BuckyOS / 商业服务商 / 产品用户 / 模型服务商分别应该怎样让 AICC 尽快支持它。

本文重点是运维维护动作：改哪个配置、期望得到什么效果、如何验收。只有在必须发布新版本时，才简要说明需要实现哪些 AICC 组件，不展开源码清单。

状态定义：

- **已实现**：代码或文档中已有明确机制，并且当前实现中可用。
- **规划中 / 未完全实现**：文档或代码中已有入口、字段、P1/P2 条目或明确说明，但不能按完整可用理解。
- **畅想**：未在当前文档或代码中出现，属于本文为了完整性补充的建议，不应视为近期规划。

重要边界：

- API Key、OAuth token、device credential 等私有授权材料属于用户私有数据，默认应保存在用户自己的 Zone / system_config / 本地运行环境中。
- BuckyOS 项目方不应保存普通用户自己的 API Key。
- 如果商业服务商提供托管 Key，那是服务商与用户之间的商业托管能力，必须单独明示，不属于 BuckyOS 开源默认机制。
- Provider 自声明的 `local`、`privacy` 等信息不能直接作为安全真相源；`local_inference` 这类安全语义必须由本地管理员或可信 system_config 确认。

## 0. 新模型适配的基本判断

上线新模型或新厂商时，先按下面顺序判断需要哪类维护：

1. **只是已有 Provider 新增模型，且协议兼容**：优先维护 metadata / routing 配置，不需要发版。目标是让 AICC 知道模型 ID、能力、成本估算、逻辑目录挂载和路由偏好。
2. **新厂商兼容已注册协议**：用户或服务商可以新增 Provider Instance，选择 Provider Profile 或大致协议族，配置 `base_url`、授权信息和模型发现策略。后端自动解析具体 Protocol Adapter，通常不需要 BuckyOS 发版。
3. **新厂商协议不兼容现有 Protocol Adapter**：需要 BuckyOS 项目方发布新版本，注册新的 Protocol Adapter，再配套发布 Provider Profile、Provider Rules、Model Driver 和验收用例。
4. **模型能力类型本身是新的**：例如新增 API type、输入输出形态或调度语义，通常需要发版更新 AICC 协议、inventory schema、路由策略和测试。

每个模型原厂使用独立 `.model.json`，每个官方支持的 Provider 厂商使用独立 `.provider.json`。内置 Provider 的代码只实现无法声明化的行为；特殊 dialect 也先通过 `.provider.json` 的有界规则维护，schema 不足时先评审统一扩展，不能把常规模型、operation 或参数表直接写入代码。未被官方支持的小型 Provider 或自建代理使用 `custom + 用户明确选择的协议族 + {}`，按未改写的标准模型名搜索全部 Model Driver，不自动获得任何官方渠道的名字映射。

云更新配置按确定程度分成两个维护面：

- **模型事实 / 逻辑确定服务**：维护相对稳定、可由模型能力事实决定的信息，例如模型 ID、provider driver、支持的 `api_types`、上下文长度、多模态能力、是否支持 tool/function calling、是否支持 streaming、默认 `logical_mounts`、弃用状态、替代模型建议等。这部分变更应尽量可审计、可缓存、可随版本内置。
- **运营策略服务**：维护变化更频繁、带运营判断的信息，例如价格估算、套餐/免费额度/超额价格、健康度、可用性、推荐权重、限流、熔断、灰度、区域偏好、成本优先或质量优先策略等。这部分可以独立于模型事实更快更新，也应允许服务商提供自己的策略。

metadata 基线和运营策略都有两种分发形态：

- **云端更新**：通过配置订阅（[config_feed](../../arch/config_feed.md)）发布：官方在 buckyos.org 用 `cyfs-dir` 发布签名快照，各 Zone 按信用表验签、合成，生效配置的 `generation` 变化后 AICC 统一收敛所有落后的 Provider 库存（[driver_metadata_update_protocol.md](../driver_metadata_update_protocol.md)）。没有灰度分组和多版本投放。
- **随版本内置缓存更新**：面向新安装用户或离线安装场景。新版本应携带发布时最新的模型事实基线和默认运营策略基线，使新用户即使没有云端更新，也能直接体验发布时已知的新模型。

### 0.1 统一更新验收流程

无论更新通过云端配置分发，还是通过发布新版本分发，都应按同一套验收流程执行。区别只在于交付物不同：云端更新交付模型事实配置 / 运营策略配置 / provider settings，发版更新交付版本包和随版本内置缓存。

1. **准备更新内容**：明确本次更新的 provider、model、api type、逻辑目录、模型事实变更、运营策略变更、routing 变更、是否需要 adapter 发版。
2. **新增或更新测试用例**：每次支持新模型、新 Provider、新逻辑目录挂载或新的用途路由配置（用途 → 模型、“不可用时”策略），都应补充对应用例；同时标记本次更新会影响的旧用例。
3. **测试环境配置更新**：先把云端配置或版本包发布到测试环境，不直接进入发布环境。
4. **测试环境相关用例验收**：先执行本次新增用例和相关旧用例，覆盖 inventory、metadata 解析、exact model、logical model、用途表与“不可用时”策略、成本估算、禁用策略和错误返回。
5. **测试环境全量验收**：相关用例通过后，再执行 AICC 全量用例，确认没有破坏旧 Provider、旧模型和旧路由策略。
6. **发布环境上线**：测试环境全量通过后，才把云端配置或版本包发布到发布环境。
7. **发布环境相关用例验收**：上线后先执行本次更新相关用例，确认发布环境配置、授权、网络和实际 Provider 状态正确。
8. **发布环境全量验收**：最后执行一次 AICC 全量用例，作为本次更新完成的验收点。

测试用例命名应能支持“按需求找相关用例”。建议命名中包含：`aicc`、更新类型、provider driver、provider instance 或厂商名、model id 或 model family、api type、逻辑目录、场景。例如：

- `aicc.metadata.openai.gpt-4.1.logical-llm-chat`
- `aicc.provider.openai-compatible.new-provider.models-list`
- `aicc.route.llm-code.same-model-on-unavailable`
- `aicc.cost.openai.gpt-4.1.estimate`
- `aicc.regression.routing.global-exact-model-weights`

如果测试框架支持 tags，应同时维护 tags，例如 `provider:openai`、`model:gpt-4.1`、`api_type:llm`、`logical:llm.chat`、`update:metadata`、`update:routing`。如果 tags 机制尚未落地，至少要用命名约定保证可以通过关键字筛选相关用例。

## 1. BuckyOS 项目方

BuckyOS 项目方维护公共协议、默认模型事实基线、默认运营策略基线、默认逻辑目录、官方可分发的模型信息，以及需要随版本发布的 AICC 能力。

### 1.1 metadata、能力、成本、健康度、逻辑目录挂载

#### 已实现

- **维护模型事实基线**：当已支持的厂商发布新模型时，项目方可以更新随版本携带的 driver metadata。应补充或修正模型 ID、`api_types`、`capabilities`、上下文长度、`logical_mounts`、是否弃用、替代模型建议等逻辑上较确定的信息。
- **维护默认运营策略基线**：项目方可以维护估算延迟、基础健康度和默认推荐权重；不内置备用模型，兜底 LLM 默认关闭（[aicc_router.md §9](../aicc_router.md#9-fallback-与失败处理)）。价格只在渠道与计费条件已确认时维护于 Provider Rules，不在 Model Driver 中保存默认价格估算；无可靠来源时保持 unknown。
- **维护云端发布内容**：先把改动提交到仓库的 `src/frame/aicc/driver_metadata/`，运行 `config-feed lock`，再用 `config-feed build/sign/verify` 生成签名发布文件夹，交给 buckyos.org 的 `cyfs-dir` 发布（[driver_metadata_update_protocol.md](../driver_metadata_update_protocol.md) §4–§5）。每个配置项整文件覆盖，不跨来源合并；回滚就是用旧内容重新发布一次。官方给出比例价的 Provider 要跟踪其官方调价并更新价格项，跟不上就删掉那家的价格项。
- **维护对应测试用例**：模型事实或运营策略更新都必须同步新增或更新验收用例，并明确会影响哪些旧用例。用例应覆盖新模型出现在 inventory、能力字段正确、逻辑目录挂载正确、成本/权重策略生效、用途覆盖与“不可用时”策略行为正确。
- **期望效果**：Zone 拉取到新快照、验签与合成通过后 `generation` 才推进；之后统一收敛全部落后库存，每个 Provider 只有在真正完成重建后才推进自己的 applied seq，没跟上的继续用旧库存参与路由。
- **验收方法**：按 [config_feed.md](../../arch/config_feed.md) §9 在测试环境发布一个测试发布者的文件夹，验证：信用表外、信用为负、kid 不符、`iat` 回退或超前的快照被拒；ObjId 不符的配置项被拒；合成后建不出 catalog 或 registry 时生效配置不变；`generation` 推进后各 Provider 收敛，失败的 Provider 继续可路由并退避重试；只改逻辑树时不重建库存。
- **保底回滚**：如果模型事实配置导致错误能力或错误挂载，应回滚事实配置；如果运营策略导致错误路由，应优先回滚策略配置。回滚后重新 `service.reload_settings`，确认 `models.list` 和 route trace 恢复预期。

#### 规划中 / 未完全实现

- **官方订阅源运维**：buckyos.org 上 `cyfs-dir` 的部署、官方发布者私钥保管和发布审批属于独立运维，不在 BuckyOS 仓库里。
- **metadata 可信来源展示**：`metadata_feed.status` / `metadata_items.list` 给出每项的来源（预装 / 发布者 / 本机覆盖）、信用和被遮住的候选，Desktop AI Center 的“配置订阅”卡片和设置页展示它们。
- **动态成本、套餐、免费额度、超额价格**：当前已有成本估算和 quota 字段入口，但不能完整获取真实套餐与余额。2026-09-25 已删除 builtin Model Driver 价表，目标只采信 Provider discovery、响应或已确认适用的 Provider Rules 价格；旧的运行时 Model Driver 价格 fallback 仍待删除，不得继续作为维护价格的入口。
- **真实健康度和熔断恢复**：inventory 和 route 中已有 health / quota / error 相关字段，但完整云端健康度采集、熔断、恢复策略不能按已完成理解。
- **产品化 Provider 管理 UI**：AI Center PRD / 原型中已有 Provider 管理、Usage / Balance、Routing UI、health / quota 展示等内容，但不能按当前完整产品能力理解。

#### 畅想

- 官方维护全球主流模型健康度、价格、推荐路由的实时服务。
- 官方提供模型能力认证或兼容性认证。
- 官方提供稳定的 BuckyOS Provider marketplace。
- 信用表（`system/publisher_trust`）决定谁发布的 metadata 可信，管理员可以像管理 CA 证书一样增删、调低或停止信任发布者；第三方发布者同样以 DID + 公钥加入。
- 官方维护模型弃用 / 替代建议库，辅助逻辑目录自动迁移。

### 1.2 版本发布：新协议、新能力、新 Provider adapter

#### 已实现

- **何时必须发版**：当新厂商不兼容任何已注册的特定 API 代际 Adapter，或者已有 Adapter 无法正确调用其协议时，需要发布新版本；不能通过给新接口 Adapter 增加旧协议分支来规避发版。当新模型引入 AICC 尚不认识的新 API type / method / 输入输出形态时，也需要发布新版本。
- **发版组件清单**：需要实现或更新 Provider adapter、Provider settings 解析、inventory 生成、成本估算、协议转换、错误映射、metadata 基线、默认逻辑目录挂载、用途覆盖和验收测试。
- **随版本携带本地缓存**：版本包应包含发布时最新的模型事实基线、默认逻辑目录基线和默认运营策略基线。这样新安装用户在没有云端更新的情况下，也能识别该版本已支持的新模型，并获得可用的默认路由和成本/健康度策略。
- **随版本携带验收用例**：版本发布必须带上新增或更新的测试用例，并保证用例命名能识别 provider、model、api type、逻辑目录和更新类型，方便后续只跑相关用例。
- **期望效果**：升级版本后，用户只需选择 Provider Profile 或大致协议族，并配置授权和必要的 `base_url`；AICC 自动按新接口优先顺序解析 Protocol Adapter、获取模型列表、生成 inventory，并按逻辑目录完成路由。
- **验收方法**：先在测试环境安装版本包，用真实或 mock Provider 验证 `/models` 拉取、`models.list` 输出、exact model 调用、logical model 路由、“不可用时”策略、错误返回和成本估算；相关用例通过后执行全量用例。发布环境上线后重复相关用例和全量用例。对新 API type 还应验证 helper / typed inference 调用链。

#### 规划中 / 未完全实现

- 新 API Type / method 的扩展流程已在文档中定义：每新增一个 method，需要同步 API schema、标准 method 集合、Provider inventory、Router 用途表 / policy、Provider adapter、task-manager 状态和测试。
- `aicc 逻辑模型目录.md` 中有 v0.4 待办：多语种 TTS、图像模型 tier、`agent_runtime` fallback 语义、多模态 any-to-any schema 收敛。
- P1 中还有 UI 模型树展示、Agent 多角色模型映射、应用侧 route overlay 组合基础设施、详细 score breakdown。
- Acceptance test 文档中列出了真实 Provider 矩阵、mock provider、L3/L4 验收等，但部分工具和测试链路仍是待实现或未完全迁移状态。

#### 畅想

- 官方为每类新能力提供独立认证测试套件和兼容性徽章。
- 官方提供长期维护的 Provider plugin API 和插件市场。
- 官方提供模型迁移助手，在厂商下线模型时自动生成版本升级建议。

### 1.3 BuckyOS 项目方不应维护的内容

#### 已实现 / 当前原则

- 普通用户 API Key 不应由 BuckyOS 官方云端保存。用户自己的授权配置应保存在自己的 Zone / system_config 中，主要是 `services/aicc/settings`。
- AICC usage log 不是最终财务账本；最终账务应由对应服务商或官方 SN 服务端负责。AICC 本地 usage log 只能作为本地记录和调试依据。
- `local_only` / `local_inference` 的安全判断不能只信 Provider inventory 自声明。是否可信应由本地管理员、产品服务商或可信 system_config 决定。

#### 规划中 / 未完全实现

- metadata 来源展示来自 `config_feed` 的合成记录；不做撤销，作废一项靠发修正版、本机覆盖或调低发布者信用。
- 更细的隐私、合规、密钥托管 UI 需要产品化实现。

#### 畅想

- 官方提供端到端密钥硬件保护和跨设备私钥托管方案。

## 2. 使用 BuckyOS 开源项目开发商业产品的服务商

服务商可以完全跟随 BuckyOS 项目更新，也可以为了稳定性、SLA 和商业能力提供自己的更新服务。

### 2.1 跟随 BuckyOS 项目更新

#### 已实现

- **接收 BuckyOS 的模型事实和运营策略基线**：服务商可以直接使用预装 metadata，也可以订阅官方源；生效配置的 `generation` 变化后 AICC 统一收敛所有 applied seq 落后的 Provider，再叠加服务商运营策略。
- **维护产品默认 Provider settings**：服务商可以预置或引导用户通过 AICC 管理 API 配置 `services/aicc/settings`，包括 Provider Instance、`provider_profile_id`、协议族、`base_url`、是否启用和模型发现策略等。`protocol_adapter_id` 由 Known Profile 固定或由自定义 Provider 接入测试解析；管理 RPC 和 Web UI DataModel 也直接使用 `base_url`。
- **维护产品默认路由**：服务商可以管理系统级 `services/aicc/settings.routing`，设置用途表的管理员层（用途 → 精确模型、“不可用时”策略、是否打开兜底 LLM，可锁定）、默认逻辑目录、Provider 权重、禁用列表和 exact model 权重（[aicc_router.md §11](../aicc_router.md#11-用途表与配置层次)）。
- **维护服务商相关用例集合**：服务商跟随 BuckyOS 更新时，应把本产品启用的 Provider、模型、逻辑目录和路由策略映射到测试用例命名或 tags 上，确保能筛选出本次更新相关用例。
- **期望效果**：产品用户配置自己的 API Key 后，就能看到服务商认可的新模型；逻辑模型调用会按服务商的默认策略路由到新模型。需要备用时由管理员或用户为用途打开“不可用时”策略，系统不自动换模型。
- **验收方法**：先在服务商测试环境写入 settings / `routing`，调用 `service.reload_settings` 后执行相关用例，再执行全量用例；测试环境通过后上线发布环境，并再次执行相关用例和全量用例。相关用例至少检查 Provider 是否启用、模型是否出现、逻辑目录与用途表（`routing.usecases`）是否符合预期、exact model 和 logical model 是否能成功返回。

#### 规划中 / 未完全实现

- AI Center PRD / 原型中已有更完整的 Provider 管理、Routing、Usage / Balance UI，但不能按当前完整产品能力理解。
- 更完整的 L4 真实 Provider 矩阵验收、动态模型矩阵生成仍需要产品化和持续维护。

#### 畅想

- 服务商提供上游 BuckyOS 版本兼容性认证报告。
- 服务商按行业场景维护“推荐 BuckyOS 版本 + 推荐模型栈”的组合包。

### 2.2 服务商自己的更新服务

#### 已实现

- **提供自营 Provider 网关**：如果服务商希望统一接入多个上游模型，可以提供已注册协议的服务入口，然后在产品侧把它配置成一个 Provider Instance，维护自己的 Profile、Adapter、`base_url`、授权策略和 discovery 设置。
- **发布服务商模型事实包**：服务商可以用 `config-feed` 工具以自己的 DID 签名发布 metadata 配置项，用户把它加入信用表（信用低于官方时只补充、不覆盖官方的同名项）。
- **发布服务商运营策略包**：服务商可以独立维护成本估算、额度策略、健康度、推荐权重、灰度和熔断策略。这类策略可以比模型事实更新更频繁，也应能单独回滚。
- **发布服务商默认路由策略**：服务商可以更新 `services/aicc/settings.routing`，例如让 `llm.chat` 优先走新模型，让 `llm.code` 保持旧模型（管理员层 `usecases`），或为不同 Provider 设置权重。路由策略应优先引用模型事实中的逻辑目录，再叠加运营策略中的权重；健康度只用于展示和告警，不改变路由。
- **新增或更新服务商测试用例**：服务商自己的 Provider 网关、metadata 包和默认路由策略都应有对应测试用例。用例命名应能反映服务商网关、上游 Provider、模型族、逻辑目录、成本或 quota 场景。
- **期望效果**：服务商可以在不等待 BuckyOS 发版的情况下，把协议兼容的新模型推给产品用户；如果出现质量或稳定性问题，也可以通过 metadata / `routing` 回滚。
- **验收方法**：先在服务商测试环境发布模型事实包 / 运营策略包 / routing / provider settings，执行本次新增用例和相关旧用例，再执行全量用例；测试环境通过后再发布到正式环境，重复相关用例和全量用例。相关用例至少验证 Provider 列表、模型列表、逻辑目录挂载、exact model 调用、logical model 调用、“不可用时”策略、禁用策略和错误返回。若服务商维护价格或额度字段，还应验证 route 输出中的成本估算和 quota 字段是否符合产品预期。

#### 规划中 / 未完全实现

- 官方发布源（buckyos.org 的 `cyfs-dir`、官方公钥）仍需运维交付；发布工具、锁文件和客户端的拉取、验签、合成、收敛已在仓库中实现，不做灰度分组。
- 租户级 quota、套餐、动态 cost estimate：AICC 文档已有 `CostEstimateOutput`、`quota_state`、P1 条目，但完整商业账务不是 AICC 当前完成项。
- 按 App / Agent / 会话使用不同路由：请求级 `session_overlay` 已删除，改用路由策略组（[aicc_router.md §12.2](../aicc_router.md#12-控制面设计)）。AICC 已有策略组和 App 绑定；会话绑定由 lib_opendan 的会话配置 `route_group` 传入，会话侧与界面不按已完成理解。
- metadata 签名和可信分发由公共组件 `config_feed` 提供（信用表 + 发布者签名），官方源的部署属于运维。

#### 畅想

- 服务商建立自己的模型认证矩阵和 SLA。
- 服务商提供企业级模型市场、私有模型仓库、审计和合规报表。
- 服务商对不同客户提供定制模型路由策略包。
- 服务商维护跨厂商统一账务和成本优化服务。
- 服务商提供行业模板：代码助手、客服、文档总结、私有知识库、本地优先等。
- 服务商提供托管式 Provider 网关，并对模型能力、成本、健康度做统一治理。

### 2.3 服务商的授权与安全责任

#### 已实现 / 当前原则

- 用户自带 API Key 默认不应上传给 BuckyOS 官方云端。服务商如果只是分发 BuckyOS 产品，应让用户把 API Key 保存在自己的 Zone / system_config 中。
- 服务商可以在自己的产品中实现托管 Key，但这必须作为明确商业托管能力处理，并与 BuckyOS 开源默认机制区分。
- 服务商不能把不可信远程代理标成 `local_inference`。如果服务商提供托管网关，应明确标记其远程属性、隐私边界和数据处理责任。

#### 规划中 / 未完全实现

- 更完整的密钥托管 UI、来源标记、审计记录、租户隔离需要产品化实现。
- 服务商用 `config-feed` 工具以自己的 DID 签名发布 metadata；回滚就是重新发布旧内容，不做灰度交付。

#### 畅想

- 服务商提供密钥托管的硬件级保护、合规证明和跨区域灾备。

## 3. 产品用户

产品用户维护自己的 Provider 授权、路由偏好、预算、隐私和临时新模型接入。用户的核心目标是：在官方或服务商还没有发版适配前，尽量通过配置先把协议兼容的新模型用起来。

### 3.1 API Key 或其他授权策略

#### 已实现

- **新增或修改 Provider 授权**：用户通过 AICC `provider.add/update` 管理接口维护 `services/aicc/settings`，配置 API Key、`base_url`、Provider Instance、`provider_profile_id`、协议族和启用状态；AICC 使用调用者 token 和 revision CAS 写 system-config，前端不直接写。管理 RPC、Web UI DataModel 和 settings 使用同一字段名；用户不要求填写 API 代际或 `protocol_adapter_id`。
- **使用 OpenAI-compatible 新厂商**：用户只需确认大致协议族，新增 Provider Instance 并填写厂商提供的 `base_url` 和 API Key，不需要区分 Responses、Chat Completions 等代际。后端接入测试优先验证官方新接口，再验证当前已注册的历史接口并固化结果；运行时不重新探测。
- **使用官方 SN Provider**：`sn-ai-provider` 使用独立 `sn-openai` 派生 Adapter。用户可以选择静态 API Key，或使用设备签名登录 SN 并缓存短期 token；动态登录状态只属于 SN 层，不进入 OpenAI 基础 Adapter，也不透传 BuckyOS `verify-hub` session。
- **期望效果**：`models.list` 能看到该 Provider，并列出用户配置或 Provider `/models` 返回的新模型。
- **验收方法**：配置后调用 `service.reload_settings`，再调用 `models.list`。如果 Provider 不出现，优先检查启用状态、Profile、Adapter、`base_url` 和授权；如果 Provider 出现但模型不出现，检查 discovery 结果与 Model Driver catalog。

#### 规划中 / 未完全实现

- AI Center UI 管理 Provider 授权、余额、Provider 状态属于 PRD / 原型内容，不能按当前完整实现理解。
- `quota.query` 查询额度和预算状态已有协议形态，但完整实现未完成。
- 用户级 metadata 信任管理和签名展示只能算预留，因为 metadata `signature` 字段已有，但校验未完成。

#### 畅想

- 用户一键导入第三方 Provider 包并完成授权。
- 用户在本地自动检测 API Key 权限、套餐类型和可用模型。
- 用户端提供授权风险评分，提示某 Provider 是否可信。

### 3.2 自定义路由策略

#### 已实现

- **指定新模型直接使用**：用户可以用 exact model 形式调用新模型，例如 `new-model@provider-instance`。这适合先验证新模型是否可用。
- **把新模型选给用途**：在用途表里把 exact model 选给 `llm.chat`、`llm.code`、`llm.plan` 等用途：管理员写管理员层，普通用户写自己的用户层或策略组（`routing.usecase.set`、`buckyos ai usecase set`）；需要备用时为用途打开“不可用时”策略。管理员还可以修改 `services/aicc/settings.routing` 调整 Provider 权重、禁用旧 Provider 或覆盖逻辑目录。
- **按 App 或会话使用不同路由**：用户建路由策略组，绑定到某个 App / Agent，或由会话通过 `route_group` 使用；请求只能用 `policy` 收紧（例如 `no_fallback`、`local_only`），不能选模型。
- **补充本地 metadata**：如果新模型已经能调用，但能力、成本或逻辑目录识别不准确，用户可以添加 `$BUCKYOS_ROOT/etc/aicc/driver_metadata/local/<driver>.json` 或 system-config override，补充 `api_types`、`capabilities`、`logical_mounts`、成本估算等。
- **期望效果**：logical model 调用不需要写死新模型 ID，也能按配置路由到新模型；新模型不可用时返回真实错误，用途打开了“不可用时”策略才换一次模型。
- **验收方法**：调用 `models.list` 检查 exact model 和 `logical_mounts`，用 `routing.usecases` 检查用途表；发起 logical model 请求，检查 route trace 是否命中新模型；禁用或降低新模型权重后再次调用，确认按配置选择；上游故障时确认没有自动换模型。

#### 规划中 / 未完全实现

- 用户层、策略组和 App 绑定存在 AICC RDB；会话绑定在 lib_opendan 的会话配置。AI Center 的用途页、策略组页和会话里选择策略组的界面以 AI Center PRD 为准，不按已完成理解。
- AI Center UI 管理模型目录、Routing、Usage / Balance 属于 PRD / 原型内容。
- Agent 多角色模型映射：当前由用途表（`llm.plan`、`llm.code` 等用途各自选模型）和路由策略组表达，完整 UI 不能按完成理解。
- 详细 score breakdown 列为 P1。

#### 畅想

- 用户可视化 route trace 和成本模拟。
- 用户自定义模型角色模板，如 coding、summary、private-local。
- 用户对不同 Agent / App 使用图形化策略编排。
- 用户在本地自动比较多个模型的质量、速度和成本，然后生成推荐路由。

### 3.3 官方未适配前的保底方法

#### 已实现

- **保底方法一：协议兼容时新增 Provider Instance**。如果新厂商兼容已注册 Protocol Adapter，用户选择 Provider Profile，配置 `base_url` 和 API Key，执行 `service.reload_settings` 后即可尝试使用。
- **保底方法二：直接用 exact model 调用**。如果只是已支持 Provider 发布新模型，且 adapter 能调用该模型，用户可以先用 `new-model@provider-instance` 直接测试，不必等待逻辑目录挂载。
- **保底方法三：写 local metadata override**。当新模型可调用但 AICC 不知道它的能力或逻辑目录时，用户写本地 metadata override，补充 `api_types`、`capabilities`、`logical_mounts`。
- **保底方法四：在用途表里选新模型**。把新模型直接选给用途（`routing.usecase.set`），需要备用时打开“不可用时”策略；管理员也可以写 `services/aicc/settings.routing` 的逻辑目录覆盖。这样应用侧继续使用 `llm.chat` 等逻辑名，不需要立刻改业务代码。
- **验收方法**：先 exact model 调通，再 `models.list` 看 inventory 和逻辑挂载，最后用 logical model 调用验证路由。验收顺序应从“能调用”到“能被发现”再到“能被逻辑路由选中”。

#### 规划中 / 未完全实现

- 对不兼容任何已注册代际 Adapter 的全新 Provider，通常仍需要独立 Adapter 代码支持，用户无法只靠配置完整接入。
- 第三方发布者的可信由信用表管理（`system/publisher_trust`），AICC 展示每项来源与状态。
- 对新模型自动测试能力并生成 override 目前没有明确已实现机制。

#### 畅想

- 一键测试新模型能力并生成 local override。
- 一键导入第三方 Provider 包。
- 用户端自动推荐新模型应挂载到哪些逻辑目录。

## 4. 模型服务商 / 中间商

目前模型服务商 / 中间商一般不会对 BuckyOS 提供定制服务。乐观情况下，如果 BuckyOS 成为有影响力的项目，它们可能主动适配 BuckyOS。由于当前没有明确实现或近期规划，本节整体按“畅想”处理。

### 4.1 提供 BuckyOS 兼容接口

#### 已实现

- 无。当前通常是 BuckyOS、商业服务商或用户通过已有厂商协议或 OpenAI-compatible 协议主动适配模型服务商，而不是模型服务商主动提供 BuckyOS 专用接口。

#### 规划中 / 未完全实现

- 无明确项目内规划。

#### 畅想

- 提供 BuckyOS AICC-compatible API。
- `/models` 直接返回 AICC `ProviderInventory`，包含模型 ID、能力、成本、健康度、quota、逻辑目录建议和版本号。
- 提供 BuckyOS 专用接入文档、mock endpoint 和测试 key。

### 4.2 维护 BuckyOS metadata 和 inventory

#### 已实现

- 无。当前主要由 BuckyOS 项目方、商业服务商或用户侧 metadata override 维护；模型服务商没有已实现的主动维护通道。

#### 规划中 / 未完全实现

- 无明确项目内规划。

#### 畅想

- 主动维护 BuckyOS driver metadata，并在发布新模型、下线旧模型、调整价格时同步更新。
- 提供 `inventory_revision`、全量 replace、`inventory_changed` 事件。
- 提供模型弃用 / 替代建议，让 AICC 自动迁移逻辑挂点。
- 通过 `config_feed` 提供 metadata 签名、`iat` 版本和重新发布即回滚的能力。

### 4.3 提供动态成本、额度和健康信息

#### 已实现

- 无针对 BuckyOS 的模型服务商主动支持机制。AICC 当前能承接相关字段，但真实成本、额度、健康度主要仍由 BuckyOS adapter、本地配置或服务商自建网关转换后提供。

#### 规划中 / 未完全实现

- 无明确项目内规划。

#### 畅想

- 提供动态 `CostEstimateOutput`。
- 提供 BuckyOS 原生 quota、billing、health、route trace 扩展。
- 提供包月、免费额度、超额价格、缓存价格、阶梯价格等可供调度器使用的信息。
- 提供 BuckyOS 官方认证 Provider 插件。
