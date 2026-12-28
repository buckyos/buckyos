# AICC 配置订阅更新 TODO：可信订阅源、通用组件与价格基准

2026-11-27 立项，代码基线 `cbd8bbc4f`，11-28 按 `6cd56b362` 复核，11-28 晚按 `40e63ce11` 再对齐一次（这次的差异见 §2.2）。owner 答复了三轮：11-27 的 Q1–Q17（§12）、11-28 的细则（§12.1）和 N1–N3（§12.2），正文已全部按答复改写。按第三轮答复补齐的细则在 §12.3，有异议再改。11-29 完成阶段 A、B 和官方源首发。实现、验证及发布记录见 §16，B2 运维见 §16.6。

本文是 [Driver Metadata 云更新上线 TODO](aicc-driver-metadata-cloud-update-todo.md)（2026-09-25）的超集。owner 11-28 要求结合现有实现把旧 TODO 整体过一遍，去掉不再需要的流程，结果在 §9、§10。两份不一致时以本文为准。

实施方先读 §1、§2，再按 §11 的步骤做。官方发布与调价操作见[配置订阅发布流程](../doc/arch/config_feed.md#86-官方源验签与更新)。

## 1. 目标与原则

### 1.1 owner 原话

2026-11-27：

> **AICC 的配置文件更新**
>
> 核心原则是从可信订阅源下载配置，用户可以配置多个订阅源。
>
> 配置是一个 named object，需要验证来源（有签名），原理上用户只信任可信的来源。
>
> 多个配置合并，相同配置项，高可信度的来源覆盖低可信度。同样的可信度，新的覆盖旧的。合并后的配置保存在本地，后续如果订阅更新失败，也不影响使用。（这些配置都有预装版本）
>
> 上述机制是系统的通用机制，应该抽象成公共组件。
>
> AICC 可以更新的配置主要是 driver meta data + 官方 provider 的配置（比如 open router 的模型名映射文件）。
>
> 价格信息在 driver meta data 里有基准值（一个模型家族里，某个模型定义为 1.0，其它的则为比例）。这样 provider 不需要定义所有的模型的价格，只需要定义基准值对应的不同货币单位值即可，比如 1.0 = 0.5 美金 / 2 RMB（允许 1 个基础单位用不同货币结算的时候值不同）。
>
> 价格信息的原则宁可不准确也不估算。也就是说 provider 的默认配置是无价格信息，上面的 driver meta data 中价格信息只有在 provider 中显式集成后才会生效。

2026-11-28（§12.1 的答复，摘要；原文在 §12.1）：

> 配置的发布目前不走 buckyos，用 cyfs-ndn-dir-server，那边是个单独的运维工作。（核心配置底层用更简单的设施让 buckyos 不会产生循环依赖）
>
> 官方只是在这个配置中返回的信用高，用户可以像管理 SSL 的 CA 证书一样自己调整。
>
> 按设计这个函数背后是一组系统配置，决定了某个 did 在某个领域里发布的内容的信用。not allowed 就是信用小于 0 了。
>
> 这种静态价格配置都要删除，违反了“宁可不准确也不估算”的原则。配置文件里敢写，就说明官方有机制能可信的更新价格。
>
> 不做汇率转换，provider 支持什么货币，就显示什么货币。

2026-11-28（§12.2 N1–N3 的答复，摘要；原文在 §12.2）：

> 如果官方的 provider 有明确的定价，要维护（系统需要在第一次更新后才能拿到价格），这个机制主要是防止用户装了个老版本立刻启用，老版本自带的价格错误误导用户。
>
> 发布者的信用只影响远端配置合成。本地预装的是合成后的配置。用户调整信用后，只是影响下一次配置 pull，要生效至少要更新一次配置并用新合成的配置覆盖当前生效的配置。
>
> 现在 AICC 可以成为另一个 AICC 的 provider，也可以给当前 zone 内的用户计费。那边应该对管理员设置价格做了更详细的设计。

### 1.2 原则

- **P1** 配置只从订阅源下载，用户可以配置多个订阅源。
- **P2** 每份配置都是 Named Object，带发布者签名。验证的是发布者，不是传输通道。
- **P3** 多源合并：同一配置项，信用高的覆盖低的；信用相同时，新的覆盖旧的。
- **P4** 合并结果保存在本地，订阅更新失败不影响使用。所有配置都有预装版本。
- **P5** 这套机制做成系统公共组件，AICC 是第一个使用者，组件里不写 AICC 的概念。
- **P6** AICC 通过订阅更新的配置主要是 Model Driver metadata 和官方 Provider 的配置。后者包括 OpenRouter 的模型名映射，它现在就在 `openrouter.provider.json` 的 `model_driver_vendor_prefixes` / `model_driver_overrides` 里。
- **P7** 价格基准：Model Driver 给相对价格，一个价格组里的基准模型为 1.0，其余模型写成比例。Provider 只声明 1.0 在各币种下值多少钱，不同币种的值可以不按汇率换算。
- **P8** 价格宁可不准确也不估算。Model Driver 里的相对价格只是参考值；Provider 默认没有价格，有没有价格最终由 Provider 显式配置决定。配置里写了价格，就说明官方有机制可信地更新它；没有这种机制的静态价格一律删除。预装版本不带价格，系统第一次拉取更新之后才有价格，免得装了旧版本就用上旧版本里过时的价格。
- **P9** 信用由系统配置决定：一个函数 `trust(发布者 DID, 领域)` 返回整数，小于 0 就是不允许。官方发布者只是在这份配置里预设的信用高，用户可以像管理 SSL 的 CA 证书一样自己调整。信用只在合成远端配置时起作用：调整之后，下一次拉取合成出新配置、覆盖当前生效的配置，才生效。
- **P10** 核心配置的发布和验证不依赖 BuckyOS 自己的设施，避免循环依赖：发布用独立运维的 `cyfs-dir`；客户端用钉在信用表里的公钥验签，不在运行时解析 DID，不用 Zone 的密钥作用域，取文件用普通 HTTP(S)。
- **P11** 不做汇率转换。Provider 用什么货币就显示什么货币；不同币种的价格不互相比较。
- **P12** 价格和 Provider 的 URL 绑定（owner 11-29：“价格信息是和 Provider url 绑定的，即使是同一个 provider，不同的 URL 价格也会不同。这个和价格配置下发有关。”）。价格项里每条基准写明它是哪些官方 URL 的价格；实例的全部端点都在其中才有比例价，同一个 Provider Profile 指向代理、其它地区或套餐端点的实例没有价格。官方地址变了，价格项要跟着发新地址的价格。

已有裁决里和本单相关的，继续有效：

- 只有 API 类型和协议客户端升级需要发版本，其余（包括内置 Provider 的能力升级）都靠配置更新（[协议客户端 TODO](aicc-provider-protocol-client-todo.md) 目标第 7 条）。本单就是交付这条“配置更新”通道。
- 模型事实只从 Model Driver 读，目录不认识的模型名就是不识别，不给默认值。
- AICC 不自动换模型或 Provider，Provider 不可用不影响默认路由（[aicc_router.md §9](../doc/aicc/aicc_router.md)、[用户视角路由 TODO](aicc-user-centric-routing-todo.md)，后者已在 `82fc3952a` 实施）。metadata 更新直接改变默认路由，不钉住、不要求确认（它的 Q1）。价格对路由的影响见 §7.6，与它的交点汇总在 §15。
- 价格分两套（[用户策略与 Credit TODO](aicc-user-policy-credit-todo.md)，已在 `413814fe1` 实施；`4a823aa86` 把策略拆成“定义”和“分配”，并且不再预置默认策略）：本单管的是 Provider 成本价；面向用户的 Credit 价目表是 Zone 管理员的本地配置，不走订阅。两者的交点见 §7.6 第 3 条、§7.7。
- Provider 在返回里报的费用要折算成 Credit，不做货币化（owner 11-28，见 [旧 PR 回收 TODO](aicc-stale-pr-salvage-todo.md) B2-8）。走 Provider Rules 里 Provider 级的 `reported_cost {currency, semantics}` 声明，不按模型声明。
- 默认允许 breaking change，不做旧格式兼容（`AGENTS.md`）。旧的 index / manifest / track 协议、`revisions/` 缓存、catalog 文件里的 `revision_seq` 直接删除，不迁移。

### 1.3 对原话的理解（owner 已确认，裁决见 §12）

- **配置项的粒度**沿用 AICC 现在的来源选择单位：一个 `(catalog_kind, catalog_id)` 文件就是一个配置项，整项覆盖，不做字段合并。通用组件只认“命名空间 + 种类 + id”，不解析内容。
- **“新”**指发布者签进对象里的 `iat`（JWT 标准字段，秒），不是下载时间。不同发布者各自的序号不可比，不能用序号比新旧。
- **“可信度”就是信用**，属于发布者，不属于下载地址。同一个发布者的快照从官方地址、镜像还是离线拷贝取来，信用都一样；地址只决定从哪儿取。
- **“领域”**就是命名空间（例如 `aicc`），可以用 `*` 表示所有领域。
- **预装版本是一份已经合成好的配置**（N2），不归属哪个发布者，不受信用影响；它是系统第一次拉取之前的生效配置，之后作为远端配置的底。它的每一项也带 `iat`，和远端选出的那一项比新旧。这样新二进制改过的项会盖过旧的云端项，没改过的项不会盖掉更新的云端热修（这就解决了旧 TODO 的 D7）。前提是预装版本和发布文件夹从同一个目录、同一份锁文件生成，见 §5。
- **本机管理员的手工覆盖**（现在的 local 目录和 system-config 两层）是两个最高信用的本地来源，不需要签名。
- **“宁可不准确也不估算”**：按比例算出的价格可以和渠道真实价格有出入，例如某个模型单独打折、或者有峰谷价，这可以接受。但凡是没有显式集成、或者官方没有机制维护的地方一律不出价格，不从官方价、相近模型或别的渠道推一个出来。

## 2. 现状（2026-11-28 晚按 `40e63ce11` 核对）

行号都按 `40e63ce11`（HEAD）。11-28 晚另一处的旧 PR 回收工作正在改 AICC 的 `storage/`、`provider/`、`runtime/`、`service/inference.rs`、`call/`、`protocol/` 和 `buckyos-api/src/aicc_client.rs`，还没有提交，工作区里这些文件的行号会对不上，按函数名找。

| 方面 | 现在的代码 | 与原则的差距 |
| --- | --- | --- |
| 订阅源 | 只有一个源：`CloudUpdateConfig { enabled, source_url, interval_secs }`（[cloud_update.rs:119](../src/frame/aicc/src/service/cloud_update.rs#L119)），默认关闭、没有默认地址，存在 `services/aicc/driver_metadata_update` | P1 |
| 来源验证 | index 不带期望 ObjId 直接取（`fetch(&index_url, None)`）。manifest 和文件按 index 给的 ObjId 校验。没有任何发布者签名，信任根是 index，而 index 只靠传输层保护 | P2、P9 |
| 凭据 | 把 AICC 的 service session token 交给 `CyfsNdnClient`，由它以 `Authorization: Bearer` 发给任意 `source_url`（[cloud_update.rs:239-246](../src/frame/aicc/src/service/cloud_update.rs#L239-L246) 的 `fetch_ndn_object`，token 来自 [service/mod.rs:545](../src/frame/aicc/src/service/mod.rs#L545)、在 [:585](../src/frame/aicc/src/service/mod.rs#L585) 传入） | 安全缺陷，随 `cloud_update.rs` 删除 |
| 版本 | 全局 manifest `revision_seq` 加本机高水位 `metadata_target_seq`。builtin 用常量 `BUILTIN_CATALOG_REVISION_SEQ = 26`（[settings/mod.rs:23](../src/frame/aicc/src/settings/mod.rs#L23)），二进制升级不推进它。每个 catalog 文件还各有一个手工维护的 `revision_seq`，aicc 源码里约 90 处引用（不含 `cloud_update.rs` 和测试） | P3，旧 D7，Q10 |
| 合并 | `system-config > local > cloud > builtin` 固定四层，按 `(kind, id)` 整文件选择（[settings/mod.rs:674](../src/frame/aicc/src/settings/mod.rs#L674) `MetadataSources::resolve`）。没有信用概念，也没有时间比较 | P3、P9 |
| 本地保存 | cloud 层存成 `data_dir/driver_metadata/cloud/revisions/<seq>/` 加 `state.json`，从不清理。合并结果不落盘，每次在内存里由四层重建 | P4 只做了一半 |
| 通道与灰度 | 只有 AICC 读 `BUCKYOS_UPDATE_CHANNEL` / `BUCKYOS_ROLLOUT_GROUP` 环境变量，`supported_features` 写死为空（[service/mod.rs:586-593](../src/frame/aicc/src/service/mod.rs#L586-L593)）。系统里没有升级通道 | 删除（§9 D6） |
| 收敛失败 | Provider 的库存刷新失败、或者没跟上当前序号时 `routable = false`，它的模型全部退出路由（[runtime/mod.rs:299](../src/frame/aicc/src/runtime/mod.rs#L299)）。失败后只在下一次更新事件或 Provider 定时刷新时再试 | 违反“Provider 不可用不影响默认路由”（§6.5） |
| metadata 变化时的收敛 | `reconcile_inventory` 对每个 Provider 都重新做一次网络 discovery（[provider/runtime.rs:774](../src/frame/aicc/src/provider/runtime.rs#L774)） | 放大单个 Provider 故障（§6.2） |
| 可更新种类 | `model_driver`、`provider_rules`、`known_provider`。逻辑树仍写在 Rust 里（[model_defaults.rs:616](../src/frame/aicc/src/service/model_defaults.rs#L616) `builtin_logical_model_definitions()`、[:944](../src/frame/aicc/src/service/model_defaults.rs#L944) `builtin_logical_tree_overlay()`）；路由 TODO 的 R0–R2 已在 `82fc3952a` 改完 | 旧 D10，现在可以做 |
| 价格 | 只在 Provider Rules 顶层 `model_pricing`（[catalog/schema.rs:604](../src/frame/aicc/src/catalog/schema.rs#L604)），每条都是绝对价：16 份 Provider Rules 里有 12 份带静态价，共 334 条（glm 101、bailian 96、openai 34、gemini 34、doubao 18、minimax 17、claude 15、kimi 6、fal 4、typesafe 3、doubao-speech 3、deepseek 3），没有静态价的是 OpenRouter（实时价）、SN、豆包 Agent Plan、zone-aicc（上游 AICC 经 discovery 给的 Credit 价） | P8：全部删除（§7） |
| 默认无价格 | custom Provider 的规则体是 `{}`，没有价格；OpenRouter 用 discovery 实时价，加 Provider Rules 里声明为 USD 的 `reported_cost`；zone-aicc 同样，`reported_cost` 声明为 `credit:<上游主机>` | 已满足 |
| 价格来源顺序 | Provider Rules 静态价优先于 discovery 价（[provider/inventory.rs:1078-1111](../src/frame/aicc/src/provider/inventory.rs#L1078-L1111)）。结算时，声明了 `reported_cost` 币种的 Provider 以它报的费用为先（`execution/mod.rs` 的 `completion_cost`） | 改为实时价优先（Q12） |
| Rust 里的价格特判 | 豆包 `/plan/` 端点清空价格（[inventory.rs:1091](../src/frame/aicc/src/provider/inventory.rs#L1091)、[call/mod.rs:642](../src/frame/aicc/src/call/mod.rs#L642)）；fal 的价格查询挂在 `provider_profile_id == "fal"` 上（[registry.rs:367](../src/frame/aicc/src/provider/builtin/registry.rs#L367)） | Provider 事实不该写在 Rust 里 |
| 汇率 | `catalog.cost_in_usd`（[catalog/mod.rs:453](../src/frame/aicc/src/catalog/mod.rs#L453)）读 Known Provider catalog 上可选的 `exchange_rates`（没有任何内置文件写了它）；路由刚实施的 `not_pricier` 用它把两边折成 USD 比较（[policy/pricing.rs:469](../src/frame/aicc/src/policy/pricing.rs#L469)，经 [routing/usecase.rs:278](../src/frame/aicc/src/routing/usecase.rs#L278) 的 `to_usd` 字段传入，它在 [service/inference.rs:1785](../src/frame/aicc/src/service/inference.rs#L1785)、[:1942](../src/frame/aicc/src/service/inference.rs#L1942) 构造，都调 [:1990](../src/frame/aicc/src/service/inference.rs#L1990) 的 `usd()`），成本上限的预估成本也折成 USD（[inference.rs:1560](../src/frame/aicc/src/service/inference.rs#L1560)） | P11：删除汇率（§7.7） |
| 管理接口 | `driver_metadata_update.get/set`（[management.rs:916](../src/frame/aicc/src/service/management.rs#L916)），Desktop 在 [CloudUpdateCard.tsx](../src/frame/desktop/src/app/ai-center/components/home/CloudUpdateCard.tsx)（显示在 AI Center 的 Provider 页）。`set` 清不掉 `source_url`（[ports.rs:204](../src/frame/aicc/src/service/ports.rs#L204)）。RBAC 在 [rbac_config.rs:188](../src/kernel/buckyos-api/src/rbac_config.rs#L188) | 重做 |
| 验收用例 | `test/aicc_test/acceptance/cloud_update_cases.ts`、`cloud_update_fixture_service.ts`、`cloud_update_transaction.ts` 按旧协议写 | 重写 |

### 2.1 能复用的部件

| 需要 | 已有 | 位置 |
| --- | --- | --- |
| JSON 对象的 ObjId | JCS（RFC 8785）后取 sha256；签名形式和未签名形式的 ObjId 相同 | cyfs-ndn `ndn-lib/src/object.rs`：`try_build_named_object_by_json` :373、`named_obj_to_jwt` :463（EdDSA，header 带 kid）、`verify_named_object_from_jwt` :425 |
| 用给定公钥验 JWT | `decode_json_from_jwt_with_pk(jwt, &DecodingKey)` | buckyos-base `name-lib/src/utility.rs` :163 |
| 防回退的先例 | 新候选的 `iat` 比现有的小就拒绝；`iat` 相同但内容不同算冲突 | [node_daemon/src/zone_boot_resolve.rs:313](../src/kernel/node_daemon/src/zone_boot_resolve.rs#L313)（LKGS 写法：tmp 文件 + rename，:108） |
| 发布订阅源的服务器 | cyfs-gateway 的 `cyfs-dir` server（`NdnDirServer`）：把一个目录（`semantic_root`）当静态目录发布，普通文件会被自动转成 FileObject（旁边生成 `.cyobj`），HTTP GET 返回文件内容 | cyfs-ndn `ndn-toolkit/src/cyfs_ndn_dir_server.rs`；cyfs-gateway `src/components/cyfs-gateway-lib/src/server/cyfs_dir_server.rs` :85-139（`CyfsDirServerConfig`） |

按 P10 **不用**：name-client 的 DID 解析、DID Document 里的密钥作用域（`zone:publish`）、`CyfsNdnClient`（它的默认 path-obj 验证依赖 name-client，响应带了 `cyfs-path-obj` 就会验，验不过就失败）、homestation 的 `verify_jwt`（依赖 DID 目录）。`BuckyOSMachineConfig.trust_did`（`did:web:buckyos.org` / `.ai` / `.io`，没人读）也不复用，信用表另起一份（§3.2）。

### 2.2 11-28 晚的新提交与本单的关系（按 `40e63ce11` 核对）

`6cd56b362` 之后 AICC 又有 `4a823aa86`、`277b963de`、`40e63ce11` 三个提交。元数据、库存、价格、路由求值的代码（`catalog/`、`provider/`、`runtime/`、`settings/`、`cloud_update.rs`、`model_defaults.rs`、`driver_metadata/`）都没有动，§2 的差距全部还在，只是 `inference.rs`、`management.rs` 的位置变了；另有几处行号原来就没对准，这次一起改正。和本单有交集的是下面几处：

| 变化 | 位置 | 对本单的影响 |
| --- | --- | --- |
| **不再预置默认策略**：原来首次建库写入 `type:admin`、`type:user` 各一条“全部可见、系数 0”，现在新 Zone 的策略列表是空的。没有可见模型的账户就没有可调用的模型；策略里不写系数时按 1.0。Add Provider 向导可以选“开放给谁”和“免费”（免费即在这些层把这个 Provider 的系数设为 0） | `4a823aa86`；`policy/mod.rs` 的 `coefficient`；[aicc_user_policy.md §2](../doc/aicc/aicc_user_policy.md)；`providers/wizard/providerAccess.ts` | 推翻原来 §7.6 第 3 条“开箱不计费、新装系统不受影响”，已改写 |
| 策略拆成“定义”和“分配”（`policy.catalog.list`、`policy.definition.*`、`policy.assignment.*`），AICC 存储从版本 5 升到 6，node_updater 认 6 | `4a823aa86`；`storage/mod.rs`、`storage/policy/catalog.rs`、`node_updater/readers.toml` | §15 里“存储版本 4”改为 6；`generation_floor` 的做法不变（仍然不为本单升存储版本） |
| **路由新增“分配给用户的策略组”一层**：管理员把自己的策略组分配给某个用户（`routing.bindings.set {user_id, group_id}`，存在 `aicc_routing_binding`，`owner = zone`、`scope = user:<id>`），层次变为 `默认 < 管理员 < 分配给该用户的策略组 < 用户 < App 组 < 会话组`；`routing.preview` 增加 `view` | `277b963de`；`service/inference/usecases.rs`、`routing/usecase.rs`、[aicc_router.md §11.2](../doc/aicc/aicc_router.md) | §6.2.1、§8.3 第 5–6 条的层次补上这一层；它也是本机数据，不走订阅 |
| 用途界面改版：用途表改成用途卡片（`UsecaseCards.tsx`，每张卡片仍显示“来源”），编辑改成弹窗，“恢复为跟随下一层”改叫“使用默认设置” | `277b963de`、`40e63ce11`；[AI_Center_PRD.md](../product/ai_center/AI_Center_PRD.md) | §8.3 第 7 条按新界面改写 |
| [旧 PR 回收 TODO](aicc-stale-pr-salvage-todo.md)（11-28 立项，未实施）把两件价格的事交给本单的 A7：`Pricing` 增加 `video_input_token` / `video_output_token`，允许 token 计价带附加费（来自 #757）；OpenRouter 实时价里的按次费记成 `Request` 附加费（现在被丢掉，只记一条说明，[provider/builtin/openrouter.rs:488-505](../src/frame/aicc/src/provider/builtin/openrouter.rs#L488-L505)）。它的 B2-2 给 `AiUsage` 补计量维度（视频 token、`compute_seconds`、`megapixels`），工作区里已有未提交的改动 | 该 TODO §3 末尾 | 并入 §7.3、§7.4、A7；`relative_pricing` 与 `Pricing` 同构，新增的维度两边一起有 |
| 其余：API Token 改为选择配额策略签发、Usage 事件带执行状态、错误码改走 `Detailed`（工作区未提交） | — | 无关 |

## 3. 通用组件：配置订阅（`config_feed`）

### 3.1 概念

- **配置项（item）**：一个 JSON Named Object（对象类型暂定 `cfgitem`）。身份是 `namespace`（例如 `aicc`）、`kind`、`id` 三者；头部带 `iat`、`schema_version`；正文 `content` 由使用者定义，组件不解析。
- **发布者（publisher）**：一个 DID，加上它用来签名的公钥。
- **源快照（feed snapshot）**：发布者签名的 Named Object JWT（对象类型暂定 `cfgfeed`）。claims 里有 `publisher`、`namespace`、`channel`、`iat`、`exp`，以及该发布者在这个命名空间、这个通道下当前提供的全部配置项 `(kind, id, obj_id, path, iat, schema_version)`。一次发布只签这一次，各项内容靠 ObjId 绑定。
- **信用表（publisher trust）**：系统配置，见 §3.2。
- **订阅源（source）**：只是一个下载地址 `{ url, enabled, interval_secs, channel }`。地址不带信用；从哪个地址取到的快照，都按签名者的信用算。所以镜像、CDN、离线拷贝不需要另外配置信任。
- **预装版本（preinstalled）**：嵌入二进制的一份已经合成好的配置（N2），不归属哪个发布者，不受信用影响。每项的 `iat` 与发布文件夹里的同一项一致（§5）。使用者可以让某些种类不预装（AICC 的价格项就不预装，§7.3）。

### 3.2 信用：`trust(did, domain) -> i32`

按 owner 11-28 的说法，信用是一个函数，背后是一组系统配置，像 SSL 的 CA 证书列表：

```json
{
  "publishers": [
    { "did": "did:web:buckyos.org",
      "keys": [ { "kid": "did:web:buckyos.org#feed-1", "jwk": { "kty": "OKP", "crv": "Ed25519", "x": "..." } } ],
      "trust": { "*": 100 } },
    { "did": "did:web:acme.example",
      "keys": [ { "kid": "did:web:acme.example#feed", "jwk": { } } ],
      "trust": { "aicc": 50 } },
    { "did": "did:bns:buckyos", "trust": { "*": -1 } }
  ]
}
```

- **取值**：`trust(did, domain)` = 该发布者的 `trust[domain]`，没有就取 `trust["*"]`；信用表里没有这个 DID 就是 -1。小于 0 表示不允许：它签的快照直接拒收。
- **公钥钉在表里**（P10）：验签只用这里的 `keys`，不解析 DID Document。换密钥就是更新这张表（新二进制带新的默认值，或者管理员自己加）。
- **默认值随二进制发布**：官方发布者 `did:web:buckyos.org` 和 `did:bns:buckyos`，信用 `{ "*": 100 }`，公钥由运维提供（阶段 B）。
- **系统配置**：Zone 级 system-config key `system/publisher_trust`，格式同上，按 `did` 覆盖默认值（整条替换）。管理员可以调高、调低、设成负数停止信任，也可以加新的发布者。key 不存在时就是默认值。
- **上限**：发布者的信用最高 899，保证本机覆盖（900、1000）永远在所有订阅内容之上（Q5）。
- 这张表不只给 AICC 用：`domain` 是命名空间，以后别的使用者直接用同一个函数。
- **信用只在合成时用**（N2）：它决定远端快照能不能参与、谁覆盖谁。管理员改了信用表，当前生效的配置不变；下一次拉取（或者手动 `check_now`）合成出新配置后才生效。预装版本不受信用影响。

### 3.3 合成规则

每次拉取到新的有效快照（或者 `check_now`）时合成一次，得到新配置，覆盖当前生效的配置。对每个 `(kind, id)`：

1. **远端候选**：每个发布者最近一次验证通过的快照里的该项。去掉 `trust(发布者, namespace)` 小于 0 的、本机不支持的（`schema_version` 不认识）、单项校验（`validate_item`）不过的。
2. **远端选一项**：按 `(信用, iat)` 取最大。信用和 `iat` 都相同但 ObjId 不同时，算冲突：保留上一次合成选中的那个，没有上一次就按发布者 DID 的字典序取第一个，并在状态里记下冲突。
3. **和预装比新旧**：远端选出的那一项和预装版本里的同一项按 `iat` 比，新的胜，相同时取远端的。只有一边有就取那一边。预装版本不按信用排除（N2）。
4. **本地层在最上面**：system-config（1000）和 local 目录（900）里有这一项，就用本地层的。
5. 快照不再列出某项，表示这个发布者不再提供它，下一次合成时低一级的候选（或者预装）重新显现。不做撤销（Q6）：要作废预装的某项，就发一个修正版盖掉它；紧急情况用本地覆盖，或者调低这个发布者的信用（下一次合成生效）。
6. 合成完成后交给使用者做整体校验（`validate_merged`）。不通过时不采用这次的新输入：保留当前生效的配置，并记下是哪个发布者的哪次快照引起的。

本地层改动（settings reload 调 `reload_local()`）和二进制升级（预装指纹变了）都用已缓存的快照立刻重新合成，不等下一次拉取；信用表的改动不触发合成。

另外：
- `iat` 比本机时间超前 24 小时以上的快照和配置项一律拒绝，防止出现一个“永远最新”的项。
- 一个快照里每个 `(kind, id)` 只有一项。客户端不认识它的 `schema_version` 就跳过，用预装或其它候选，等客户端升级（按 breaking change 原则，不为旧客户端同时发多个版本）。

### 3.4 获取与验证流程

对每个启用的订阅源，按间隔加随机抖动执行。每次检查前重新读一次信用表和订阅源列表，不加 watch：

1. 用普通 HTTP(S) GET 取 `<url>/<namespace>/<channel>/snapshot.jwt`（Q9），`channel` 默认 `stable`。404 表示这个源不发布这个命名空间，不算错误。**请求不带任何本 Zone 凭据。** 响应头里的 `cyfs-*` 一律忽略。
2. 验签：按 header 的 kid 在信用表里找公钥，claims 的 `publisher` 必须是这把公钥所属的 DID，`trust(publisher, namespace)` 必须不小于 0；`namespace`、`channel` 要和请求的一致。
3. 防回退（按发布者，不按地址）：快照的 `iat` 不得小于这个发布者已接受的快照；相等但 ObjId 不同算冲突，拒绝。从镜像取到同一份快照时什么也不做。
4. 只下载本机还没有的配置项：按快照里的 `path`（相对 `<url>/<namespace>/`）取，自己计算 ObjId，与快照里的 `obj_id` 比较。
5. 对每一项检查快照里的 `(kind, id, iat)` 与对象头一致，再做 `validate_item`。
6. 用这份新快照和当前的信用表合成一次（§3.3），再做 `validate_merged`。
7. 全部通过后依次：原子替换这个发布者的缓存，用新合成的配置覆盖当前生效的配置，推进 `generation`，发事件。

任何一步失败，缓存和生效配置都不变。失败原因写进这个地址的状态，下次按指数退避重试，上限是正常间隔。

快照的 `exp` 过期只告警（发布者停更，或者地址被冻结），不丢弃已有数据（P4）。

### 3.5 本地保存

```text
<data_dir>/config_feed/<namespace>/
  publishers/<did 的文件名形式>/snapshot.jwt   # 该发布者最近一次验证通过的快照（iat 高水位就是它）
  sources.json                                 # 各地址上次成功、失败的时间与原因
  objects/<obj_id>.json                        # 按 ObjId 存的配置项，共用
  merged/state.json                            # generation、内容摘要、预装指纹、每项的来源（发布者 / 本地层 / 预装、信用、iat、obj_id）和被遮住的候选
```

- 写法：tmp 文件 + fsync + rename，同 LKGS。
- 启动：`merged/state.json` 有效、预装指纹没变、引用的对象都在时，直接使用，不联网。预装指纹变了（二进制升级）、本地层变了，或文件损坏时，用缓存、预装和本地层重新合成。第一次启动、还没有任何缓存时，生效配置就是预装版本加本地层。
- `generation: u64` 只增，只在合成后的内容摘要变化时加 1。
- 清理：`objects/` 只保留当前生效配置和各发布者当前快照引用的对象。
- 新增的持久数据登记到 [node_updater/readers.toml](../src/kernel/node_updater/readers.toml)：`system/publisher_trust`、`system/config_feed/sources`、`config_feed` 目录。

### 3.6 接口草案（Rust）

```rust
pub struct ItemKey { pub kind: String, pub id: String }

pub struct ItemHeader {
    pub namespace: String,
    pub key: ItemKey,
    pub iat: u64,                   // 秒
    pub schema_version: u32,
}

pub struct FeedItem { pub header: ItemHeader, pub content: serde_json::Value, pub obj_id: ObjId }

pub struct SourceConfig { pub url: String, pub enabled: bool, pub interval_secs: u64, pub channel: String }

pub struct PublisherTrust {
    pub did: String,
    pub keys: Vec<PublisherKey>,            // kid + JWK
    pub trust: BTreeMap<String, i32>,       // domain 或 "*"
}

pub trait TrustStore: Send + Sync {
    fn trust(&self, did: &str, domain: &str) -> i32;
    fn key(&self, kid: &str) -> Option<(String /* did */, DecodingKey)>;
}

#[async_trait]
pub trait FeedConsumer: Send + Sync {
    fn supports(&self, header: &ItemHeader) -> bool;
    fn validate_item(&self, item: &FeedItem) -> Result<(), String>;
    async fn validate_merged(&self, merged: &MergedSet) -> Result<(), String>;
}

#[async_trait]
pub trait LocalLayer: Send + Sync {   // 本机覆盖：AICC 的 local 目录、system-config
    fn layer_id(&self) -> &str;
    fn trust_level(&self) -> i32;
    async fn load(&self) -> Result<(String /* revision */, Vec<FeedItem>), String>;
}

pub struct MergedSet {
    pub generation: u64,
    pub digest: String,
    pub items: BTreeMap<ItemKey, SelectedItem>, // 含来源和被遮住的候选
}

impl ConfigFeed {
    pub async fn open(opts: FeedOptions /* namespace, data_dir, preinstalled, local_layers, consumer, settings, fetcher, generation_floor */) -> Result<Arc<Self>>;
    pub fn current(&self) -> Arc<MergedSet>;            // 启动后总是有值
    pub fn subscribe(&self) -> watch::Receiver<u64>;    // generation
    pub async fn check_now(&self) -> Result<CheckReport>;  // 拉取并合成；也用于让信用调整立刻生效
    pub async fn reload_local(&self) -> Result<()>;
    pub async fn status(&self) -> FeedStatus;            // 各地址、各发布者状态 + 每项来源
    pub async fn start(self: &Arc<Self>);
    pub async fn shutdown(&self);
}
```

- `settings` 读信用表和订阅源列表：生产实现读 system-config 加本机测试文件（§4），测试用固定值。
- `fetcher` 是 trait：生产用 reqwest 做普通 GET，测试用假实现。
- `generation_floor`：第一次建 `merged/state.json` 时 `generation` 的起点，由使用者给（AICC 的用法见 §6.2）。
- 发布端的函数放在同一个 crate，供 §5 的工具使用：`build_item`、`build_snapshot`、`sign_snapshot(key, kid)`、`verify_folder`。

### 3.7 放在哪

新建 crate `src/kernel/config_feed`（Q8），依赖 `ndn-lib`（ObjId、JWT）、`name-lib`（JWT 工具）、`reqwest`。不依赖 name-client、ndn-toolkit，也不放进 `buckyos-api`。第一期只接 AICC。

### 3.8 不做

- 不做字段级合并。
- 不做撤销（Q6）。
- 不在运行时解析 DID，不用 path-obj（P10）。
- 不为旧客户端同时发多个 `schema_version`。
- 不做灰度分组、不读 `BUCKYOS_UPDATE_CHANNEL` / `BUCKYOS_ROLLOUT_GROUP`。
- 不上报更新状态。
- 不做 TypeScript 版本。将来前端或 Deno 侧需要时再按同一格式实现。

## 4. 默认配置与本机测试

- **默认信用表**随二进制发布（§3.2）：`did:web:buckyos.org`、`did:bns:buckyos`，信用 `{ "*": 100 }`。
- **默认订阅源**随二进制发布：`https://aimeta.buckyos.org`，默认启用，6 小时加 ±10% 抖动（§12.1 第 9 条）。
- **订阅源列表的系统配置**：Zone 级 system-config key `system/config_feed/sources`，`{ "sources": [ { "url", "enabled", "interval_secs", "channel" } ] }`，按 `url` 覆盖默认值；要停用默认地址就写一条 `enabled: false`。所有使用 `config_feed` 的服务共用，不按命名空间分。
- **RBAC**：`system/publisher_trust` 和 `system/config_feed/sources` 管理员读写、各服务只读，替换 [rbac_config.rs](../src/kernel/buckyos-api/src/rbac_config.rs) 里 `driver_metadata_update` 那两处（:188 的策略和测试里的断言）。
- **本机测试**（Q7“可以先用本地配置做测试”）：节点本地文件 `etc/config_feed/local.json`，`{ "publishers": [...], "sources": [...] }`，格式同上，只在这个节点生效，覆盖在系统配置之上，状态里标“本机测试”。测试时自己生成一对密钥，公钥写进这里，私钥给 `config-feed sign` 用。
- 没有网络、订阅源停用或从未成功时，靠预装版本工作。

## 5. 发布端：发布文件夹、工具、锁文件与预装版本

发布在 BuckyOS 之外：buckyos.org 上的 `cyfs-dir` 是单独的运维工作（P10）。BuckyOS 仓库只负责生成发布文件夹、签名和校验。

### 5.1 发布文件夹（Q1）

工具生成一个可以直接当 `cyfs-dir` 的 `semantic_root` 的文件夹：

```text
<feed_root>/
  aicc/
    stable/
      snapshot.jwt            # 唯一会变的文件，最后替换
    items/
      <obj_id 的 hash>.json   # 配置项，文件名由 ObjId 决定，写入后不再改
```

- 全部是普通文件，不生成 `.cyobj`。`cyfs-dir` 会把它们自动转成自己的 FileObject，这不影响校验：客户端用普通 GET 取内容，按快照里的 ObjId 自己核对（§3.4 第 4 步）。同一份文件夹放到任何静态 HTTP 服务器、CDN 上也一样能用。
- `cyfs-dir` 配置要点：`semantic_root` 指向 `<feed_root>`；`url_prefix` 按挂载路径（例如 `/config_feed`，那么订阅源地址就是 `https://buckyos.org/config_feed`）；`mode` 用默认的 `local-link`；`signing_key_path` 不需要（客户端不看 path-obj）。
- 更新顺序：先拷新的 `items/`，最后用 rename 替换 `snapshot.jwt`。`cyfs-dir` 默认 60 秒扫描一次，替换后一个扫描周期内客户端可能取到不一致的内容而校验失败，下个周期重试即可。旧的 items 文件至少保留 7 天再删（客户端可能还在用旧快照）。

### 5.2 工具与锁文件

- **仓库是唯一事实源**：`src/frame/aicc/driver_metadata/` 下的 JSON 文件。发布文件夹和预装版本都来自这个目录。云端热修也必须先提交到仓库再发布，不允许只在云端改。
- **锁文件** `src/frame/aicc/driver_metadata/feed.lock.json`，提交进仓库，每项记 `content_obj_id` 和 `iat`。工具逐项比较内容：内容变了才给新的 `iat`，没变就沿用。因此预装版本和发布文件夹里的同一项字节一致，新二进制只覆盖它真正改过的项。
- **预装版本**：AICC 照旧把仓库里的 JSON 文件编译进二进制（价格项 `pricing/` 除外，§7.3），再加上锁文件，运行时据此构造带 `iat` 的预装配置项。不另外生成、提交一份产物。
- **CI 检查**：用 cargo test 重新计算每项的 `content_obj_id`，与锁文件不一致就失败，提示“改了 metadata 但没跑 lock”。各 catalog 文件里手工维护的 `revision_seq` 删除（Q10，§6.4）。
- **命令**（`config_feed` crate 的 bin `config-feed`）：
  - `lock <dir>`：更新锁文件；
  - `build --namespace aicc --channel stable --out <feed_root>`：生成 §5.1 的文件夹，快照未签名；
  - `sign <feed_root> --key <pem> --kid <kid> --publisher <did>`：签快照，`exp` 默认 30 天；
  - `verify <feed_root> --trust <信用表文件>`：按客户端的规则校验整个文件夹，部署前跑一次。
- 签名前跑一次 catalog 校验 + `ModelRegistry` 试建 + 三组快照测试（wire、库存、发现请求，跑法见 [协议客户端 TODO](aicc-provider-protocol-client-todo.md) 的 P1-0 和 §9）。私钥保管和谁能发布归 buckyos.org 那边的运维。

## 6. AICC 接入

### 6.1 通过订阅更新的种类

| kind | 文件 | 说明 |
| --- | --- | --- |
| `model_driver` | `models/*.model.json` | 含本单新增的相对价格（§7） |
| `provider_rules` | `providers/*.provider.json` | 官方 Provider 的配置，含 OpenRouter 的厂商前缀映射和模型改名；不再带任何价格（`model_pricing` 删除）。Provider 级的 `reported_cost {currency, semantics}` 不是价格，只声明 Provider 报的费用是什么币种（openrouter 为 USD，zone-aicc 为 `credit:<上游主机>`），留在这里，照常预装 |
| `provider_pricing` | `pricing/*.pricing.json`（新增） | 价格基准（§7.3）；**不预装**，只来自订阅 |
| `known_provider` | `known-providers/*.known-provider.json` | 去掉 `exchange_rates` 字段（§7.7） |
| `logical_tree` | `logical-tree/default.logical-tree.json`（新增，整棵树一个文件） | §8 |

custom Provider 实例的规则不走订阅，仍然是实例 settings 里的规则体。

### 6.2 替换现有实现

- 删除 `service/cloud_update.rs` 整个文件（index / manifest / track、`NdnCloudObjectFetcher`、`revisions/`），以及 `CloudUpdateClientProfile` 和那两个环境变量；改用 `config_feed`，命名空间 `aicc`。
- `MetadataSourceManager` 不再自己做四层选择：
  - builtin 变成组件的预装版本（仓库文件 + 锁文件，§5.2）；
  - cloud 变成组件的订阅内容；
  - local 目录和 system-config 变成组件的两个 `LocalLayer`，路径 `etc/aicc/driver_metadata/local` 和 key `services/aicc/driver_metadata` 都不变；
  - `CatalogSnapshot` 由组件的 `MergedSet` 构建。
- `FeedConsumer` 的实现：
  - `supports`：`schema_version` 是本客户端支持的；
  - `validate_item`：`MetadataFile::parse` 加单文件 schema 校验（catalog 自己的 `required_features` 也在这里查）；
  - `validate_merged`：`CatalogSnapshot::from_current_files`，再用当前库存试建一次 `ModelRegistry`。
- **`metadata_target_seq` 改为组件的 `generation`**。每次合成出的配置内容变了就推进它（订阅更新、二进制升级带来的预装变化、本地覆盖变化，以及信用调整之后的那次合成），Provider 收敛只看这一个值。删除 `BUILTIN_CATALOG_REVISION_SEQ`。`metadata_applied_seq` 的语义不变。
  - `generation` 的起点必须高于库存里已经存着的 `metadata_applied_seq`（存在 AICC RDB，[storage/mod.rs:51](../src/frame/aicc/src/storage/mod.rs#L51)，现在的值在 26 左右）。否则 `generation` 涨到同一个数时，没收敛的旧库存会被当成已收敛。做法：AICC 把“所有库存 `metadata_applied_seq` 的最大值 + 1”作为 `generation_floor` 传给组件，不再升 AICC 存储版本。
- **只改 metadata 时不做全量 discovery**：新增“沿用已保存的模型列表，用新 metadata 重建库存”的路径，替换 `reconcile_inventory` 里逐个 Provider 的网络 discovery；discovery 只按它自己的定时器跑。只改了 `logical_tree` 的更新连库存都不重建，只重建 `ModelRegistry`。
- **收敛失败后重试**：按指数退避再收敛，不依赖下一次更新事件。
- local 和 system-config 的变化仍然从 settings reload 路径进来，由它调用 `reload_local()`。不做文件监听，文档里写明。

### 6.2.1 订阅更新与默认路由

- 订阅只改变路由里“默认配置”这一层（`默认 < 管理员 < 分配给该用户的策略组 < 用户 < App 组 < 会话组`，[aicc_router.md §11.2](../doc/aicc/aicc_router.md)）。管理员层、分配给用户的策略组、用户层、App 和会话绑定的策略组都是本机数据（system-config 和 AICC RDB），不走订阅，也不受订阅影响。
- 按路由 TODO 的 Q1，订阅带来的默认模型变化直接生效，不钉住、不要求确认。
- **记事件**（Q17）：`generation` 变化后，用 `routing.usecases`（已实施，[service/inference/usecases.rs](../src/frame/aicc/src/service/inference/usecases.rs)）对 Zone 默认视角算一次前后对比，每个默认模型变了的用途记一条事件，写明原因（“metadata 更新：编码从 A 换成 B，来源：did:web:buckyos.org 2026-12-03”）。从“对计费用户不可用”变成可用、或者反过来的模型（§7.6 第 3 条）也记一条。

### 6.3 管理接口与界面

- AICC 用新的 RPC 替换 `driver_metadata_update.get/set`：
  - `metadata_feed.status`：命名空间 `aicc` 下每个地址、每个发布者的状态（最近成功和失败时间、失败原因、快照 `iat`、是否过期）；
  - `metadata_feed.check_now`；
  - `metadata_items.list`：每个 `(kind, id)` 当前生效的来源、信用、`iat`，以及被它遮住的候选。
- 信用表和订阅源列表是系统配置，不在 AICC 里改：control_panel 提供 `system/publisher_trust`、`system/config_feed/sources` 的读写（管理员）。Desktop 在“设置”里加一页，像系统证书管理那样列出发布者（DID、信用、来自默认还是管理员修改）和订阅地址，可以加、改、停用。
- 同步 `buckyos-api/src/aicc_client.rs` 和 Desktop 的 `api/aicc_mgr.ts`。`buckyos_admin` 等 skill 手册里提到这些 RPC 的地方要一起改（`AGENTS.md` 对 skill 同步的要求）。
- Desktop：[CloudUpdateCard.tsx](../src/frame/desktop/src/app/ai-center/components/home/CloudUpdateCard.tsx)（现在显示在 AI Center 的 Provider 页）改成“配置订阅”状态卡：各地址状态、立即检查、失败原因，链接到设置页。本地覆盖遮住了更新的官方版本时，要明确提示（“本地覆盖的 openai Model Driver 遮住了 2026-12-03 发布的官方版本”）。界面按手机宽度设计和验收。

### 6.4 删除 catalog 文件里的 `revision_seq`（Q10）

有了 `iat` 和锁文件，各 catalog 文件里手工维护的 `revision_seq` 不再有用，直接删除：

- schema：`ModelDriverCatalog`、`ProviderRulesCatalog`、`KnownProviderCatalog` 的字段和校验（[catalog/schema.rs](../src/frame/aicc/src/catalog/schema.rs)、`catalog/validation.rs`）；新增的 `logical_tree` 不带它。
- 全部内置 JSON 文件。
- 用到它的地方改用配置项的 `iat`（来自生效配置的来源信息）：库存的 `provider_rules_revision`（[provider/inventory.rs:656](../src/frame/aicc/src/provider/inventory.rs#L656)，在 [:1084](../src/frame/aicc/src/provider/inventory.rs#L1084) 取自 `rule.catalog_revision_seq`）、`catalog_revision_seq`（[provider/mod.rs:467](../src/frame/aicc/src/provider/mod.rs#L467)）等；`rg revision_seq src/frame/aicc/src` 找全（共 156 处，去掉 `cloud_update.rs` 的 39 处和测试后约 90 处）。
- `buckyos-api/src/aicc_client.rs` 的 `ProviderCatalogResponse.catalog_revision` 改为 `generation`（这个文件工作区里有未提交的改动，按名字找，不按行号）。
- Desktop：自定义 Provider 规则编辑器写入的 `revision_seq: 1`（`api/custom_provider_rules.ts`、`api/aicc_mgr.ts`）、`app/ai-center/UI_DATAMODEL.md`。custom Provider 的实例规则体同样不再带它。
- 库存快照 golden 会因此变化，变化应只出现在这些字段上：先 dump 两份比对确认，再 `AICC_INVENTORY_SNAPSHOT_UPDATE=1`。

### 6.5 收敛失败时 Provider 继续可路由（旧 D9）

现在库存刷新失败、或者没跟上当前 `generation` 的 Provider 是 `routable = false`，它的模型全部退出路由（[runtime/mod.rs:299](../src/frame/aicc/src/runtime/mod.rs#L299)）。按路由原则“Provider 不可用不影响默认路由”，改为：保留旧库存继续可路由，状态里标出落后的序号和失败原因，按 §6.2 退避重试；只有新 metadata 明确不再包含的模型才移除。启动时从未建出库存的 Provider（`startup_failures`）没有旧库存，仍然不可路由。这条是按已有原则推出来的，不是 owner 的单独裁决。

## 7. 价格：Model Driver 相对价格 + Provider 价格基准

### 7.1 要解决的问题

现在 334 条绝对价是写死的静态价格：官方调价时没有机制可信地更新，跟不上就是估算。owner 11-28：“这种静态价格配置都要删除，违反了‘宁可不准确也不估算’的原则。配置文件里敢写，就说明官方有机制能可信的更新价格。”

所以：

1. `model_pricing` 整个删除：334 条静态价和这个字段都不要了（N3）。
2. Provider 成本价只来自两处：Provider 在协议里给的实时价和实际费用（包括上游 AICC 经 discovery 给的 Credit 价，见 [AICC 当另一个 AICC 的 Provider](aicc-zone-aicc-provider-todo.md) §4.11）；官方通过订阅维护的比例价（Model Driver 的相对价格 × 价格项里的基准值）。
3. 官方给有明确定价的官方 Provider 写比例价，并且要维护（N1）。
4. **预装版本不带价格**（N1）：价格项不预装，系统第一次拉取更新之后才有价格，免得装了旧版本立刻用上旧版本里过时的价格。
5. 管理员自己定价不在本单：给 Zone 内用户计费走 Credit 价目表，对外当 Provider 走上游 AICC 的组策略和价目表，那两边已有更细的设计（N3）。

### 7.2 数据里的事实（决定 schema 的形状）

- **只用一个标量比例表达不了同一价格组内的差异。** OpenAI 的 `gpt-6.1-sol` 缓存输入价是输入价的 5%（0.1 / 2.0 美元每百万 token），`gpt-6-sol` 是 10%（0.2 / 2.0）。所以相对价格按维度写，不是一个数。
- **同一个 Provider 的不同模态，币种之间的比值不一样。** MiniMax 文本模型 M3.1-Flash 是 0.15 USD 对 1 CNY（6.67 倍）；`speech-2.8-hd` 是 1e-4 USD 对 3.5e-4 CNY（3.5 倍）；`image-01` 是 0.0035 USD 对 0.025 CNY（7.14 倍）。所以一个 Model Driver 里要能分几个价格组，每组单独给基准值。
- **同一个价格组里，各币种的比例也可能不一致。** MiniMax `speech-2.8-turbo` 是 6e-5 USD 对 2e-4 CNY（3.33 倍），和 hd 的 3.5 倍不同。不再用静态例外去补，按 P8 接受这点误差。峰谷价（例如 DeepSeek）、单个模型的折扣同理。

### 7.3 schema

Model Driver 新增价格组和每个模型的相对价格：

```json
{
  "price_groups": [
    { "id": "text",  "base": { "model": "gpt-6.1-terra", "dimension": "input_token" } },
    { "id": "image", "base": { "model": "gpt-image-2",   "dimension": "input_token" } }
  ],
  "models": [
    {
      "id": "gpt-6.1-sol",
      "relative_pricing": { "group": "text", "input_token": 2.0, "output_token": 10.0, "cache_input_token": 0.1 }
    }
  ]
}
```

- 每个价格组的 1.0 等于基准模型在基准维度上的价格。token 维度一律按每百万 token 计，按单位计价的维度按每单位计。基准模型的基准维度必须是 1.0。
- `relative_pricing` 的字段名和结构与现有 `Pricing` 一致（各 token 维度、`unit` + `amount`、`tiers`、`rules`、`addons`），只是没有 `currency`、`source_url`、`verified_at`，数值是相对 1.0 的倍数。不允许 `time_windows`（峰谷时段是渠道行为）。
- 旧 PR 回收 TODO 交过来的 `Pricing` 扩展在这里一起做，`relative_pricing` 同步得到：新增 `video_input_token`、`video_output_token`；允许 token 计价同时带 `addons`（现在 [catalog/validation.rs:653-666](../src/frame/aicc/src/catalog/validation.rs#L653-L666) 要求 `addons` 必须配 `unit`）。实现时参考 #757 的对应改动。
- 只在 `models[]` 的精确项上允许 `relative_pricing`，`patterns[]` 上不允许，免得一个通配规则给一批模型配上价格。
- Model Driver 不能出现绝对价和币种。它的相对价格只是参考值，不单独生效（Q13）。

价格基准放在单独的价格项里（kind `provider_pricing`，id 是 `provider_profile_id`，文件 `pricing/<id>.pricing.json`），不放进 Provider Rules。这样价格项可以整类不预装（N1），而 Provider Rules 在预装版本和发布文件夹里仍然字节一致、`iat` 相同（§5.2）：

```json
{
  "provider_profile_id": "minimax",
  "pricing_basis": [
    {
      "model_driver": "minimax",
      "group": "text",
      "base_urls": ["https://api.minimax.io/anthropic"],
      "values": { "USD": 0.15 },
      "source_url": "https://platform.minimax.io/docs/guides/pricing-paygo",
      "verified_at": "2026-11-27"
    },
    {
      "model_driver": "minimax",
      "group": "text",
      "base_urls": ["https://api.minimax.cn/anthropic"],
      "values": { "CNY": 1.0 },
      "source_url": "https://platform.minimaxi.com/docs/guides/pricing-paygo",
      "verified_at": "2026-11-27"
    }
  ]
}
```

- `values` 是“这个组的 1.0 在各币种下值多少钱”。不同币种的值不要求符合汇率（P7）。
- **按 URL 选**（P12，11-29 改；原来写的是按 `region` 等维度的 `match`）：基准条目的 `base_urls` 列出它适用的官方 URL，实例的每个端点都在其中才命中。**选币种**（Q11、§12.1 第 6 条）：同一个实例命中多个币种时，实例必须设置结算币种，没设就 unknown，不自动换算。
- 算价：渠道价 = 相对倍数 × 该组基准值；token 维度再除以 1e6，得到现有 `Pricing` 的每 token 单价。`tiers` 和 `rules` 里的数值按同一倍数缩放。
- **显式集成**：只有这个 Provider 的价格项里有 `pricing_basis` 命中了 `(model_driver, group)`，并且该模型在 Model Driver 里有 `relative_pricing`，才产生价格。任何一边缺失，结果都是 unknown。custom Provider、没有价格项的 Provider、以及还没拉取过更新的系统，默认都没有价格（P8）。
- **算价函数要能复用**：写成 `catalog` 里的纯函数（输入 `relative_pricing`、基准值、币种，输出一个普通 `Pricing`）。Credit TODO §3.3 末尾计划让管理员在价目表里只写“某价格组的 1.0 = N Credit”，就是用币种 `CREDIT` 调同一个函数。价格项的 `values` 里不允许出现 `CREDIT`。
- `model_pricing` 字段从 Provider Rules 的 schema 里删除（N3），连同它的编译、匹配代码（`catalog/mod.rs` 的 `CompiledPricingTable`、`apply_pricing`）。

### 7.4 来源顺序（Q12）

库存构建时按下面的顺序取第一个可用的价格：

1. discovery 实时价（协议拿到的，例如 OpenRouter、fal、上游 AICC）。OpenRouter 的按次费不再丢掉，记成 `Request` 附加费（依赖 §7.3 的“token 计价带附加费”，改 [provider/builtin/openrouter.rs:488-505](../src/frame/aicc/src/provider/builtin/openrouter.rs#L488-L505)）；
2. 价格项的 `pricing_basis` × Model Driver `relative_pricing`；
3. unknown。

结算不变：Provider Rules 声明了 `reported_cost` 币种的 Provider，以它在返回里报的费用为先（`execution/mod.rs` 的 `completion_cost`）；其余按库存价格和 usage 计算。库存和用量日志里的 `PricingSource` 增加一个 `ProviderBasis`，并记下用到的 `(model_driver, group, 基准条目)`，让界面和账单看得出这是按比例算出的价格。

### 7.5 删除静态价格，改写成比例价

- 删除全部内置 `model_pricing`（334 条）和这个字段。
- 给有明确定价的官方直连 Provider 写比例价（N1），候选是 Q14 的清单，按现在的 `provider_profile_id` 写：openai、claude、gemini、deepseek、glm、kimi、minimax、bailian（Q14 里写的 qwen，已在 `da4f5b04b` 改名）、doubao、doubao-speech（Q14 清单漏列，它有 3 条静态价，同属豆包官方直连，按“官方直连全部迁移”补上）、fal、typesafe。用各自的官方价格表推出 Model Driver 的相对价格和 `pricing/<id>.pricing.json`，不写例外。价格表不明确的（例如只有套餐、按账号议价）就不写。写了就要维护：官方调价后更新价格项再发布；维护不了的那家删掉它的价格项。
- 第三方渠道（例如豆包上聚合的 DeepSeek、GLM，用的是方舟渠道价）不写比例价，除非维护者核实了它和官方价成比例。永远不自动推断。
- **验收**：不再要求“价格不变”。价格项不预装，所以要在“已拉取过一次”的状态下比：用测试把价格项当作已拉取的订阅内容加载，迁移前后各导出一份库存快照（`AICC_INVENTORY_SNAPSHOT_DUMP`），生成一份逐模型的差异报告：价格不变、有误差（给出相对误差）、从有价变成 unknown（以及原因：峰谷价、第三方渠道、没有官方价格表……）。报告放进实施记录给 owner 看，确认后再 `AICC_INVENTORY_SNAPSHOT_UPDATE=1`。
- 两处 Rust 特判：豆包 `/plan/` 端点不出价，改成价格项里 `pricing_basis` 的 `match` 条件（`plan` 端点不命中任何基准），删掉 Rust 代码；fal 的价格查询属于协议客户端 TODO 的 P1-11，这里只登记。
- 同步文档：[provider_pricing_sources.md](../doc/aicc/provider_pricing_sources.md) 整体重写（不再有静态价格表和核验入口表，改为“价格从哪几处来”）；[driver_metadata_update_protocol.md §5.1](../doc/aicc/driver_metadata_update_protocol.md)；[driver_metadata_schema.md](../doc/aicc/driver_metadata_schema.md)、[provider_profile_schema.md](../doc/aicc/provider_profile_schema.md)。

### 7.6 对路由和计费的影响

路由 TODO 已删除 `cost_first`，价格不参与排序。Provider 成本价还在这几处起作用：

1. `not_pricier`（换下一个不更贵的模型）：逐维度比较单价，任何一边价格未知就算“不能证明不更贵”而排除。按 P11 改为只比较同一币种，币种不同同样算“不能证明”（§7.7）。
2. 请求的 `max_estimated_cost` 上限：只和同币种的预估成本比较，币种不同按现有的 `cost_currency_mismatch` 处理。
3. 计费用户的可用性：Credit 规定“没有价格且系数不为 0 的模型，逻辑路由不把它当候选，直接调用返回 `resource_not_permitted`（`reason: "unpriced"`）”。它的单价来源第 3 种是“Provider 成本 × `credit_rates[币种]`”。删除静态价格会让一部分模型从有价变成 unknown；新装的系统在第一次拉取之前，所有比例价都是 unknown。
   - **11-28 晚的变化**（§2.2）：新 Zone 不再预置“全部可见、系数 0”的默认策略，策略里不写系数按 1.0。所以原来这里写的“开箱不计费、新装系统不受影响”不再成立，影响取决于管理员怎么配：把 Provider 设成免费（Add Provider 的“免费”，或者系数 0）的，不受影响；配了 `credit_rates` 按 Provider 成本计费、而系数不为 0 的，Provider 成本 unknown 的模型对这些用户不可用（管理员自己也一样，策略对管理员同样生效）。没配 `credit_rates`、也没给模型配 Credit 价的，不管 Provider 成本有没有，模型都是 unpriced，与本单无关。
   - 落到新装系统上：管理员装好后接入官方直连 Provider、按 Provider 成本计费，在第一次拉取之前这个 Provider 的模型全部不可用，拉取之后有比例价的才可用。这是 N1（“系统需要在第一次更新后才能拿到价格”）和 Credit 的“没有价格不等于免费”叠加的结果，不加新机制。管理员在 `price.get` 的 `unpriced_models` 里能看到这批模型；§7.5 的差异报告也要列出它们。§6.2.1 的事件记下“第一次拉取后哪些模型变得可用”。

价格变化（删除、比例价上线、订阅更新）按路由 TODO 的 Q1 直接生效，并记 §6.2.1 的事件。价格不能成为自动切换 Provider 的理由：`not_pricier` 只在管理员或用户手工打开后才生效。比例价可以不精确，trace 和用量里带 `PricingSource::ProviderBasis`，让人看得出用的是比例价。

### 7.7 与 Credit 价格、货币的交点

- **Credit 价目表不走订阅。** 它是 Zone 管理员的本地配置（存在 AICC RDB），本单不碰。本单只改它的第 3 种来源“Provider 成本 × `credit_rates`”的输入：比例价的误差会按管理员的汇率进入用户的账单，所以 Credit 扣费记录里钉住的 `pricing_json` 要带上 Provider 成本的来源（`ProviderBasis` 及其基准条目）。`credit_rates` 是管理员定的结算比例，不是汇率转换，不受 P11 影响。
- **删除汇率**（P11，推翻 Q16 的答复）：
  - 删除 `KnownProviderCatalog.exchange_rates`、`ExchangeRates` 类型和校验、`CatalogSnapshot::cost_in_usd`（[catalog/mod.rs:453](../src/frame/aicc/src/catalog/mod.rs#L453)）。
  - `not_pricier`（[policy/pricing.rs:469](../src/frame/aicc/src/policy/pricing.rs#L469)）去掉 `to_usd` 参数，两边币种不同直接返回 false；`routing/usecase.rs` 的 `to_usd` 字段（:278）、`service/inference.rs` 里构造它的两处（:1785、:1942）和 `usd()`（:1990）一起删。
  - 预估成本（[inference.rs:1560](../src/frame/aicc/src/service/inference.rs#L1560)）保留 Provider 的原币种，不折成 USD。
  - 界面上价格和费用都按 Provider 的币种显示；不同币种分开汇总（现有规则“不同币种分别聚合，不换算”）。
  - 这几处是路由 TODO 刚实施的代码，改完同步 [aicc_router.md](../doc/aicc/aicc_router.md) 里 `not_pricier` 的说明（“折成 USD 比较”改为“只比较同币种”）。

## 8. 逻辑树纳入订阅（旧 TODO §5）

方向已在 2026-09-25 定下：要做，而且意义比 Model Driver 更新还大。逻辑树承载“特定用途下的默认模型优先级”，是最需要随市场频繁调整的部分。owner 11-27（Q15）：“模型路由用的逻辑树当一个文件整体更新就好，这个按设计想要简化。”

路由 TODO 的 R0–R2 已在 `82fc3952a` 完成（`parent` fallback、`cost_first`、`session_config` 都已删除），导出可以直接开始。

### 8.1 现状

`ModelRegistry::build`（[model/mod.rs](../src/frame/aicc/src/model/mod.rs)）每次收敛都完整重建逻辑树，输入有四部分：

| 部分 | 当前来源 | 能否外置为数据 |
| --- | --- | --- |
| 任务节点定义（path、api_type、min_line、mount_mode、scheduler_profile、tier，以及七个 LLM 用途到兜底 LLM 的那条边） | `builtin_logical_model_definitions()`（[model_defaults.rs:616](../src/frame/aicc/src/service/model_defaults.rs#L616)），用 Rust 构造的 `LogicalModelDefinition`（不是 serde 类型） | 需要新 schema |
| 功能路径 → 规格引用及权重、媒体家族权重 | `builtin_logical_tree_overlay()`（[:944](../src/frame/aicc/src/service/model_defaults.rs#L944)）+ `MEDIA_FAMILIES`，产出公共类型 `AiccRouteOverlay`（已可 serde） | 几乎直接可用 |
| 规格、家族、driver mount、auto mount | Model Driver catalog + 库存 | 已是数据 |
| 管理员、用户、策略组的调整 | 管理员层是 settings `routing`，用户层、策略组、App 绑定在 AICC RDB | 本机数据，不走订阅 |

### 8.2 目标形态

- 新 kind `logical_tree`，只有一个配置项 `default`，文件 `src/frame/aicc/driver_metadata/logical-tree/default.logical-tree.json`，整份更新。
- 内容两部分：
  - `tasks`：任务节点定义。这些节点就是路由 TODO 里用户看到的 29 个“用途”，外加 `llm.fallback`；七个 LLM 用途到兜底 LLM 的那条边也写在这里，不再有别的 fallback 字段。
  - `overlay`：功能路径 → 规格、家族引用及权重，以及全局权重（`AiccRouteOverlay` 的子集：`logical_tree`、`global_exact_model_weights`、`provider_weights`）。
- 外加和其它 catalog 一致的 `format`、`schema_version`、`catalog_id`（没有 `revision_seq`）。
- 用一个测试把 Rust 常量一次性导出成 builtin JSON，并做 golden 对比：导出前后的 `ModelRegistry` 完全一致（节点、引用、权重、兜底边）。之后删除 Rust 常量，JSON 成为唯一事实源，不保留双轨。
- 发布流程和其它配置项相同，不另设流程。

### 8.3 运行时改动

1. `CatalogKind` 增加 `LogicalTree`。`CatalogSnapshot` 暴露 `logical_tasks()` 和 `logical_overlay()`。schema 校验：路径合法，api_type 与路径命名空间一致，权重有限且非负，引用目标形如 `llm.<spec>` 或家族路径。
2. `ServiceModelAssembler::build`（[model_defaults.rs](../src/frame/aicc/src/service/model_defaults.rs)）的定义和 factory overlay 改为从 catalog 读。逻辑树本来就在每次收敛时重建，catalog 一变树就跟着变，不需要新的触发机制。
3. 悬空引用：`overlay` 引用了当前 Model Driver 里不存在的规格时，忽略这条引用并记诊断事件（复用 `routing_command_stale` 一类事件），不让 registry 构建失败。
4. 任务节点 path 与规格或家族名冲突时，在 catalog 校验阶段判为非法，拒绝该项；运行时不应该走到 `register_specs` 报错。
5. 管理员层、分配给用户的策略组、用户层、App 和会话绑定的策略组继续叠在默认层之上，订阅只改默认层。管理员层的 `routing_commands` 沿用已有的 stale 检测。
6. **用途被订阅删除或改名时**（整棵树一起更新，所以可能发生）：管理员层、用户层、各策略组（包括分配给用户的）里引用这个用途的配置保留不删，在用途卡片上标“这个用途已不存在”，并记事件，做法同路由 TODO 的“所选模型已不可用”。
7. 界面不另做：用途卡片已经显示“来源”（默认 / 管理员 / 我 / 策略组 / 兜底 LLM，`usecase-labels.ts` 的 `useSourceLabel`）。来源是“默认”时，再标出它来自预装还是哪个发布者、发布日期。“恢复默认”就是用途编辑弹窗里的“使用默认设置”（清除这一格，跟随下一层）。

## 9. 旧 TODO 决策项复查（11-28，结合现有实现）

owner 11-28：“旧 TODO 可以结合现有实现整体过一下，很多流程不一定必要了吧。”逐项结论：

| 旧项 | 结论 |
| --- | --- |
| D1 默认源地址与发布者身份 | 已定：默认信用表 + 默认订阅地址（§4）。运维只需要给出 buckyos.org 的地址和官方公钥 |
| D2 协议与信任链 | 已定：公钥钉在信用表里，快照签名即信任根；不解析 DID、不用 path-obj、不用 `zone:publish`（P10） |
| D3 分发拓扑与流量 | **不再需要**：静态文件，每个 Zone 每 6 小时取一个快照，内容变了才取 items，流量很小；buckyos.org 的部署是独立运维 |
| D4 默认开关与频率 | 已定：默认启用，6 小时 |
| D5 发布流程、密钥、权限 | **不在 BuckyOS 范围**：发布和私钥归 buckyos.org 的运维。仓库里只有工具、锁文件和 CI 检查 |
| D6 投放维度 | **大部分不再需要**：只留路径里的 `channel`（默认 `stable`）。删除 `BUCKYOS_UPDATE_CHANNEL` / `BUCKYOS_ROLLOUT_GROUP`、灰度分组、`supported_features`、为旧客户端发多版本 |
| D7 cloud 与 builtin 的关系 | 已定：预装是合成好的配置，作为远端配置的底，和远端选出的项按 `iat` 比新旧；锁文件保证没改过的项不变新 |
| D8 应急与回滚 | 已定，不需要 kill switch：回滚就是用旧内容重新发布；止血用本地覆盖，或者调低（像吊销 CA 一样设负）这个发布者的信用，再手动 `check_now` 让它立刻生效 |
| D9 收敛失败时 Provider 是否继续可路由 | 按已有路由原则定：保留旧库存继续可路由（§6.5） |
| D10 逻辑树 | 已定：一个文件整体更新（§8），现在可以做 |
| D11 NDN 与 AICC 的职责边界 | 已定：公共组件 `config_feed`，取文件用普通 HTTP，不依赖 NDN 客户端 |
| D12 可观测性与上报 | **不做**：本地状态由 `metadata_feed.status` / `metadata_items.list` 提供就够了 |

## 10. 旧 TODO 已确认缺陷复查（11-28，结合现有实现）

| 缺陷 | 结论 |
| --- | --- |
| service token 当 Bearer 发给任意 `source_url` | 随 `cloud_update.rs` 删除而消失；新组件不带任何本 Zone 凭据（验收项） |
| index 没有完整性和来源校验 | 随删除消失；新组件靠快照签名 |
| `revisions/<seq>/` 从不清理 | 随删除消失；新组件按引用清理 |
| `driver_metadata_update.set` 清不掉 `source_url` | 随接口删除消失 |
| 下载阶段不试建 `ModelRegistry` | 新组件的 `validate_merged` 试建 |
| 收敛失败不自动重试 | 仍存在（11-28 核对）：仍然只在下一次更新事件或 Provider 定时刷新时再试。§6.2 加退避重试 |
| `reconcile_inventory` 对所有 Provider 做全量 discovery | 仍存在（[provider/runtime.rs:774](../src/frame/aicc/src/provider/runtime.rs#L774)）。§6.2 改为沿用模型列表重建 |
| local / system-config 变更没有监听 | 不做监听，从 settings reload 调 `reload_local()`，文档写明 |

旧 TODO §3 的实现清单和 §4 的验收已全部并入下面的 §11、§13。

## 11. 实施步骤

**阶段 A：可以直接开始**

- [x] A1 `config_feed` crate：数据结构、信用函数、合成规则、本地保存、启动恢复、清理、`iat` 超前拒绝、冲突处理、读信用表和订阅源列表（system-config + `etc/config_feed/local.json`）；fetcher 用假实现，测试自己生成密钥签快照。单测覆盖 §3.2–§3.4 的每条规则。
- [x] A2 `config-feed` 工具：`lock` / `build` / `sign` / `verify`、锁文件、CI 检查（含“价格项不进预装”）（§5）。`build` 的文件夹要能在本机 cyfs-gateway 的 `cyfs-dir` 上原样发布（§13 的端到端用例）。
- [x] A3 AICC 接入组件，先只接预装和两个本地层，删除 `cloud_update.rs`。验收：三组快照（wire、库存、发现请求）不变，local / system-config 覆盖行为不变。
- [x] A4 `metadata_target_seq` 改为 `generation`（含 `generation_floor`），删除 `BUILTIN_CATALOG_REVISION_SEQ`；“沿用模型列表重建库存”的路径；收敛失败的退避重试；收敛失败时 Provider 继续可路由（§6.5）。
- [x] A5 删除 catalog 文件里的 `revision_seq`（§6.4）。
- [x] A6 删除汇率，`not_pricier` 和成本上限只比较同币种（§7.7）。
- [x] A7 价格机制：`price_groups`、`relative_pricing`、`provider_pricing` 价格项的 schema、校验、算价纯函数（可用 `CREDIT` 调用）、`PricingSource::ProviderBasis`、来源顺序（§7.4）；删除 `model_pricing` 字段和它的编译、匹配代码；价格项不进预装。旧 PR 回收 TODO 交过来的两件一起做：`Pricing` 加 `video_input_token` / `video_output_token`、允许 token 计价带附加费（§7.3）；OpenRouter 的按次费记成 `Request` 附加费（§7.4）。测试至少覆盖：没有价格项的 Provider 不出价；Model Driver 有比例但没有价格项时不出价；只有预装、还没拉取时所有比例价都是 unknown；`tiers` 和 `rules` 的缩放；多币种 `match` 与必须设结算币种；价格项里写 `CREDIT` 被拒；fal 的来源变成 `Discovery`；OpenRouter 同时有 token 价和按次费的模型，两者都进库存价格。
- [x] A8 删除 334 条静态价格，给有明确定价的官方直连 Provider 写价格项，出差异报告（§7.5）；两处 Rust 价格特判。差异报告给 owner 过目后再更新 golden。
- [x] A9 逻辑树 §8.2、§8.3 的第 1–6 条（单文件导出 + golden、Assembler 读 catalog、悬空引用降级、用途删除的处理）。
- [x] A10 默认模型变化的事件（§6.2.1）。

**阶段 B：依赖运维部署**

- [x] B1 真实 fetcher（reqwest，不带凭据）、退避、过期告警。
- [x] B2 官方源上线（实况见 §16.6）：运维在 buckyos.org 部署 `cyfs-dir`，给出地址和两个官方 DID 的公钥（kid + JWK），写进默认信用表和默认订阅源；第一次发布（价格项随这次发布第一次到达各 Zone）；官方调价时更新价格项的维护流程（运维）。
- [x] B3 管理：AICC 新 RPC（`metadata_feed.*`、`metadata_items.list`）、control_panel 读写两个系统配置、RBAC、`aicc_client.rs`、`aicc_mgr.ts`、skill 手册、Desktop 设置页与 AI Center 状态卡（§6.3）、用途卡片“来源”里的发布者（§8.3 第 7 条）。
- [x] B4 重写 `test/aicc_test/acceptance/cloud_update_*` 验收用例；`node_updater/readers.toml` 登记新的持久数据。
- [x] B5 文档（§14）。

## 12. owner 裁决（2026-11-27）

问题和我的建议在前，`>` 后是 owner 的答复；正文已按答复改写。第一轮的部分答复被第二轮推翻：Q7 的“官方源”改为信用表（P9），Q11 的例外和 Q14 的“复现不了的留作例外”改为删除静态价格（§7），Q16 的汇率改为不做转换（P11）。

1. **配置项粒度。** 建议一个 catalog 文件为一项，整项覆盖。（与现在的来源选择单位一致，组件不需要懂内容。）
> 好，但要给我一个可以发布模板文件夹，我会在buckyos.org上开一个默认可信订阅源（用cyfs_ndn_dir 实现)
2. **“新”的定义。** 建议用发布者签进对象的 `issued_at`。（不同发布者的序号不可比；下载时间可以被重放操纵。）
> iat 
3. **可信度的表示。** 建议用整数加预设（system-config 1000 / local 900 / 官方 100 / 用户添加默认 50），界面上按可信度排序显示，不暴露数字。另一个做法是固定三四档。
> 按你的建议
4. **预装版本的可信度是否等于官方。** 建议等于，再配合 §5 的锁文件。（这样可以同时解决旧 D7 的两个问题：云端永久遮住新二进制的改进，以及二进制升级不推进版本号。）
> 等于官方
5. **本机覆盖是否固定在所有订阅源之上、且不要求签名。** 建议是。（这是现在的行为，也满足旧 D10.3 的“用户调整优先”。）副作用是本地覆盖会一直遮住更新的官方版本，所以界面要提示（§6.3）。
> 是
6. **要不要“撤销”。** 例如预装的某个 Provider Rules 价格错了，官方想让它作废，而不是发一个修正版。建议第一期不做：发修正版就能盖掉预装版本，紧急情况用本地覆盖。
> 按你的建议
7. **发布密钥。** 用发布者 DID 里哪个作用域的密钥签快照：复用 `zone:publish`，还是新增一个配置发布作用域？快照的 `expires_at` 设多长（只用于告警）？建议新增作用域，`expires_at` 设 30 天。（发布配置和发布 Zone 内容是两种权限。）
> 官方是did:web:buckyos.org 和 did:bns:buckyos, 可信来源是一个系统配置，可以先用本地配置做测试
8. **组件放在哪、第一期给谁用。** 建议新建 `src/kernel/config_feed`，第一期只接 AICC，其它候选使用者（ext-tools 目录、内置 Agent 的 behavior、Known Provider 以外的系统目录）等 AICC 跑通后再定。
> 按你的建议
9. **通道和路径约定。** 建议快照路径为 `<base_url>/<namespace>/<channel>/snapshot.jwt`，通道复用将来的系统升级通道，不在快照里做 track。灰度分组第一期不做。
> 按你的建议
10. **catalog 文件里的 `revision_seq`。** 有了锁文件之后它就多余了，但库存记录（`provider_rules_revision`）和界面在用。建议本期保留、不再参与任何比较，下一轮清理。
> 直接清理
11. **一个实例匹配到多个币种时怎么选，以及同组内各币种比例不一致时怎么办。** 建议：基准条目用 `match`（例如 `region`）选币种，像现在 `model_pricing` 的做法；匹配到多个币种时，实例必须设置结算币种，没设就 unknown，不自动换算。比例不一致时（MiniMax speech 的 3.5 倍和 3.33 倍），以主要币种为准，另一个币种写 `model_pricing` 例外，或者按 P8 接受误差。请 owner 定默认取哪一种。
> 按你的建议
12. **实时价和静态价谁优先。** 现在静态价（`model_pricing`）优先于 discovery 实时价。建议改成实时价优先（呼应“尽量通过协议拿实时价格”）。会受影响的是同时有两种价格的 Provider，例如 fal。
> 按你的建议
13. **“宁可不准确也不估算”的理解**（§1.3 最后一条）是否正确。
> 正确，模型meta-driver里的价格是一个参考值，最终有没有价格还是provider显示配置(其实9成的官方provider都没有价格了)
14. **价格迁移范围。** 建议官方直连 Provider 全部迁移（openai、claude、gemini、deepseek、glm、kimi、minimax、qwen、doubao、fal、typesafe），复现不了的留作例外；第三方渠道不动。另一个做法是只上新机制，现有 334 条保持不动，以后新增的才用比例。
> 按你的建议
15. **逻辑树的剩余决策**（旧 D10.2、D10.4）：订阅首版只开放 `defaults`（权重和引用），`tasks` 暂不通过订阅更新？权重调整能否走比 Model Driver 更轻的发布流程（例如运营发布、双人确认）？建议首版只发 `defaults`。（`tasks` 就是路由 TODO 里用户看到的用途列表，通过订阅增删用途会让管理员和用户已有的用途配置失效，§8.3 第 6 条。）
> 模型路由用的逻辑树当一个文件整体更新就好 ，这个按设计想要简化。
16. **汇率要不要走订阅。** 现在 `not_pricier` 跨币种比较依赖的汇率在生产环境里没有数据（§7.7）。建议新增 kind `exchange_rates`，由官方源定期发布，过期不用；汇率只用于比较，不用于生成价格。另一个做法是由管理员在本机配置汇率（类似 Credit 的 `credit_rates`），或者干脆不做跨币种比较。
> 按你的建议
17. **订阅更新后要不要记“默认模型变了”的事件**（§6.2.1）。建议记：不加新机制，只是在 `generation` 变化时用现有的用途表算一次前后对比。
> 加事件

### 12.1 裁决带出的细则与 owner 答复（11-28）

1. **字段名**：按 Q2 用 JWT 标准字段，发布时间 `iat`，过期也随之用 `exp`（后者是我的延伸），单位秒。
> OK 
2. **密钥作用域和快照有效期**（Q7 没有单独答复）：不新增作用域，沿用 `is_key_allowed_in_scope(ZONE_PUBLISH, kid)`，DID Document 没声明作用域时任一认证密钥都可以；快照 `exp` 默认 30 天，只用于告警。
> 配置的发布目前不走buckyos,用cyfs-ndn-dir-server,那边是个单独的运维工作。 （核心配置底层用更简单的设施让buckyos不会产生循环依赖）
3. **两个官方 DID**：都算官方发布者，所以一个源可以列多个 `publishers`。前提是两个 DID 都能解析到带签名公钥的 DID Document；`did:bns:buckyos` 现在只当内置 AppDoc 的作者用，没有密钥（B2 前置）。
> 用上面的机制，官方只是在这个配置中返回的信用高，用户可以像管理SSL的CA证书一样自己调整。
4. **“可信来源是一个系统配置”**：Zone 级 system-config key `system/config_feed/sources`，所有使用 `config_feed` 的服务共用；官方源写在组件代码里，系统配置只能停用它或换镜像地址。**“先用本地配置做测试”**：节点本地文件 `etc/config_feed/sources.json`，格式相同，可以直接写测试公钥，不经 DID 解析；system-config 里的源必须写 DID（§4）。
> OK，不过按设计这个函数背后是一组系统配置，决定了某个did在某个领域里发布的内容的信用。 not allowed就是信用小于0了。
5. **发布文件夹用普通文件，不用 `.cyobj`**：`cyfs-dir` 会把普通文件自动转成它自己的 FileObject，`cyfs-obj-id` 是文件对象的 ID，不是配置项的 ObjId，所以客户端按快照里的 ObjId 自己校验。好处是同一份文件夹放到任何静态服务器上都能用（§5.1）。
> OK
6. **Q11“按你的建议”**：我的建议里比例不一致时给了两个做法。按“以主要币种为准，另一个币种复现不了的条目留作 `model_pricing` 例外”执行，这也是 §7.5“迁移前后价格不变”的要求。
> 匹配到多个币种时，实例必须设置结算
7. **Q13 的补充**：owner 说“其实 9 成的官方 provider 都没有价格了”。仓库里 15 份 Provider Rules 有 12 份带静态价（334 条），没有的是 OpenRouter、SN、豆包 Agent Plan。口径可能不同（例如指官方 API 不返回价格），不影响做法，迁移按 Q14 做。
> 这种静态价格配置都要删除，违反了“宁可不准确也不估算”的原则。配置文件里敢写，就说明官方有机制能可信的更新价格
8. **汇率数据**：从哪来、多久发一次交给运维（建议每天一次，有效期 7 天）；预装一份构建时的汇率，过期不用。
> 不做汇率转换，provider支持什么货币，就显示什么货币
9. **默认开关与频率**（旧 D4 没有答复）：官方源默认启用，6 小时加 ±10% 抖动。
> 好
旧 TODO 里仍需运维定的：D3 的流量估算、D5 的密钥保管与审批、D9、D12，见 §9。
> 旧TODO可以结合现有实现整体过一下，很多流程不一定必要了吧（这个TODO写的很早）

### 12.2 第二轮答复带出的问题（owner 11-28 已答复）

1. **N1 删除静态价格之后，官方要不要给官方直连 Provider 写比例价。** owner 11-28 说静态价格都要删，“配置文件里敢写，就说明官方有机制能可信的更新价格”。订阅就是这个更新机制，但还需要有人跟踪各家调价。（建议：写，范围按 Q14 的 11 家，不写例外，误差按 P8 接受；前提是官方发布流程有人跟踪这 11 家的价格表，跟不上的那家就删掉它的 `pricing_basis`。另一个做法是这一期一条比例价都不写，官方直连 Provider 只剩协议给的实时价和实际费用，大部分模型价格是 unknown。）
> 如果官方的provider有明确的定价，要维护（系统需要在第一次更新后才能拿到价格），这个机制主要是防止用户装了个老版本立刻启用，老版本自带的价格错误误导用户。
2. **N2 管理员把官方发布者的信用设成负数时，预装版本还用不用。** 预装归属官方发布者，严格按“小于 0 不允许”，它会被一起排除；如果本地层也没有，AICC 就没有任何 Model Driver、Provider Rules 可用。（建议：预装照样用，但排在所有候选的最后，作为兜底。理由是二进制本身是管理员选择运行的，就像停用某个 CA 不会删掉系统自带的程序。另一个做法是严格排除，状态里明确提示“已停止信任官方，AICC 没有可用的模型目录”。）
> 发布者的信用只影响远端配置合成。本地预装的是合成后的配置。用户调整信用后，只是影响下一次配置pull,要生效至少要更新一次配置并用新合成的配置覆盖当前生效的配置
3. **N3 `model_pricing` 还留不留给管理员用。** 删除的是官方写死的静态价格。管理员签了合同价、或者用的是有折扣的企业账号，自己在本机覆盖里写价格，是他自己维护的准确价格。（建议：schema 保留，只允许出现在本机覆盖里；内置文件和发布文件夹里出现就报错。另一个做法是整个删除，管理员的价格只走 Credit 价目表，那么 Provider 成本价只有协议给的和比例价两种。）
> 现在AICC可以成为另一个AICC的provider, 也可以给当前zone内的用户计费。那边应该对管理员设置价格做了更详细的设计。
### 12.3 第三轮答复带出的细则（我按答复补齐的，有异议再改）

1. **价格放进单独的种类 `provider_pricing`**（`pricing/<id>.pricing.json`），不放在 Provider Rules 里。理由：N1 要求预装不带价格；如果从预装的 Provider Rules 里剥掉价格字段，同一项在预装和发布文件夹里内容不同、`iat` 却相同，合成时会被当成冲突。单独一个种类，整类不预装就行，Provider Rules 照旧字节一致。Model Driver 里的相对价格照常预装：它只是参考值，没有价格项不会产生价格。
2. **预装不受信用影响，但仍和远端选出的项比 `iat`**（§3.3 第 3 步）。按 N2，预装是合成好的配置，所以不按信用排除。但如果新合成的配置不加比较、直接覆盖，二进制升级后、官方源还没重新发布之前，旧的远端项会盖掉新二进制里更新过的项（旧 D7 的问题）。按 `iat` 比较可以避免这一点。
3. **信用调整在下一次拉取时生效**，`check_now` 可以让它立刻生效；本地层改动和二进制升级仍然立刻用缓存重新合成（§3.3 末尾），因为它们不是信用问题。
4. **`model_pricing` 整个删除**，不给本机覆盖保留（N3）。本机覆盖仍然可以覆盖任何种类，包括价格项，这是覆盖机制本来就有的能力，不另作为“管理员定价”功能提供；管理员定价走 Credit 价目表和上游 AICC 的设计。

## 13. 验收

**离线（cargo test）**

- 信用：不在信用表里的发布者、信用为负的发布者、kid 对不上的签名、错命名空间或通道、`iat` 超前、快照回退、同 `iat` 不同内容，全部拒绝，且生效配置不变。
- 同一个发布者的快照从两个地址取到：只接受一次，按发布者记高水位。
- ObjId 与内容不符时拒绝；响应头里的 `cyfs-*` 不参与判断。
- 取快照和对象的请求里没有任何本 Zone 凭据（用假 fetcher 断言请求头）。
- 合成规则：信用高的胜；信用相同时新的胜；远端选出的项和预装比 `iat`，新二进制里更新的预装项不被旧的远端项盖掉；不支持的 `schema_version` 退回低一级候选或预装；快照不再列出的项退回低一级候选或预装；冲突时保留上次选择。
- 信用：改信用表后当前生效的配置不变，下一次拉取或 `check_now` 之后才变；把官方发布者设成负数后，它的远端快照不再参与，预装版本照常作为底。
- 某个快照导致 `validate_merged` 失败（例如与逻辑树冲突、registry 试建失败）时，整份快照被拒，生效配置和 `generation` 不变。
- 断网重启后直接使用保存的生效配置；预装指纹变化后重新合成，并且只有改过的项变化。
- `generation` 起点高于已有库存的 `metadata_applied_seq`；收敛失败的 Provider 继续可路由，退避后重试成功。
- 锁文件 CI 检查：改了 metadata 内容但没跑 `lock` 时失败；预装版本里不含价格项。
- 价格：只有预装、还没拉取时没有任何比例价；拉取一次之后出现；带 `model_pricing` 的 Provider Rules 被拒。
- 与 Credit 的组合（§7.6 第 3 条）：策略开放了某个官方直连 Provider、系数为 1、配了 `credit_rates`，拉取之前它靠比例价的模型是 `unpriced`（逻辑路由不选，直接调用返回 `resource_not_permitted` / `unpriced`），拉取之后变成 `priced`；同一个 Provider 设成免费（系数 0）时，拉取前后都可用。
- catalog 里不再有 `revision_seq`，带这个字段的文件被拒（schema `deny_unknown_fields`）。
- 价格：§11 A7 列出的用例；`not_pricier` 遇到不同币种返回 false；成本上限遇到不同币种按 `cost_currency_mismatch` 处理。
- 三组快照在 A3、A4 之后不变；A5 之后只有 `revision_seq` 相关字段变化；A8 之后的价格变化与差异报告一致。

**测试环境**

- `cyfs-dir` 端到端：`config-feed build` + `sign` 生成文件夹 → 本机 cyfs-gateway 起一个 `cyfs-dir`（`semantic_root` 指向它）→ `etc/config_feed/local.json` 里写测试发布者的公钥和这个地址 → AICC 拉取、合成、收敛 → 界面显示来源。再验证替换 `snapshot.jwt` 后一个扫描周期内的失败会在下个周期恢复。
- 两个发布者（信用不同）：同信用时新的胜；低信用发布者发的更新版本不生效；把高信用发布者设成负数后，低信用的内容生效；用旧内容重新发布实现回滚；停掉所有地址后照常工作。
- 镜像：同一份签名文件夹放到另一个地址，能被接受且不重复计算；内容被篡改的镜像被拒。

**DV（本机 Zone，需要 root 重启 AICC，要用户配合）**

- 官方源上线后观察一个完整周期：`generation` 与各 Provider 的 `metadata_applied_seq` 一致，没有 unmatched 回归，价格来源字段正确（`ProviderBasis` / `Discovery`），价格按 Provider 的币种显示。
- 做一次只改逻辑树的发布：不触发 discovery、不重建库存，路由权重按预期变化，管理员和用户的调整保留，默认模型变了的用途有事件。

## 14. 文档同步

- 重写 [driver_metadata_update_protocol.md](../doc/aicc/driver_metadata_update_protocol.md)：删除 index / manifest / track、全局 `revision_seq`、“NDN 负责验签”；改为引用 `config_feed` 的格式与合成规则，说明 AICC 的四种 kind。
- 重写 [driver_metadata_update_storage.md](../doc/aicc/driver_metadata_update_storage.md) §1–§3：`metadata_target_seq` = 组件的 `generation`，持久数据归组件；收敛失败时继续可路由。
- 新增组件文档 `doc/arch/config_feed.md`：概念、信用表、合成规则、订阅源列表、本地保存、发布文件夹与 `cyfs-dir` 部署、工具用法。
- 价格：[provider_pricing_sources.md](../doc/aicc/provider_pricing_sources.md) 整体重写，以及 §7.5 列的其余文档。
- 货币：[aicc_router.md](../doc/aicc/aicc_router.md) 里 `not_pricier` 和成本上限的说明（只比较同币种）。
- `revision_seq` 删除：[driver_metadata_schema.md](../doc/aicc/driver_metadata_schema.md)、[provider_profile_schema.md](../doc/aicc/provider_profile_schema.md)、Desktop `app/ai-center/UI_DATAMODEL.md`。
- 逻辑树：[aicc 逻辑模型目录.md](../doc/aicc/aicc%20逻辑模型目录.md)、[frozen_model_driver_and_logical_model_fs.md](../doc/aicc/frozen_model_driver_and_logical_model_fs.md)；[aicc_router.md §11.2](../doc/aicc/aicc_router.md) 存放表里“默认”一行（现在写的是 `model_defaults.rs` 的两个函数、“随发行版本”），改为生效配置里的 `logical_tree`、随订阅更新。
- [doc/aicc/README.md](../doc/aicc/README.md) 和 [provider_architecture_durable_data_schema.md](../doc/aicc/provider_architecture_durable_data_schema.md) 里提到 `driver_metadata_update` 的地方。

## 15. 与其它 TODO 的关系

| TODO | 交点 | 本单的处理 |
| --- | --- | --- |
| [用户视角路由](aicc-user-centric-routing-todo.md)（`82fc3952a` 已实施，`277b963de` 加了“分配给用户的策略组”一层） | 订阅只改它的“默认”层，变化直接生效（它的 Q1）；R0–R2 已完成，逻辑树可以导出；`routing.usecases` 已有，事件可以做；它的 `not_pricier` 和成本上限按 USD 换算，要按 P11 改成只比较同币种 | §6.2.1、§7.6、§7.7、§8 |
| [用户策略与 Credit](aicc-user-policy-credit-todo.md)（`413814fe1` 已实施，`4a823aa86` 拆成定义和分配、去掉默认策略） | 管理员给 Zone 内用户定价走它的价目表（N3）；它的单价来源第 3 种用 Provider 成本，删除静态价格、以及第一次拉取之前没有比例价，会让一批模型对按 Provider 成本计费的用户不可用，新 Zone 也不再默认免费；它计划复用本单的相对价格（“某价格组的 1.0 = N Credit”）；AICC 存储现在是版本 6 | §7.3 算价纯函数、§7.6 第 3 条、§7.7；`generation_floor` 代替再升存储版本（§6.2） |
| [旧 PR 回收](aicc-stale-pr-salvage-todo.md)（11-28 立项，未实施） | 价格数据全部归本单；它交过来 `Pricing` 的视频 token 维度、token 计价带附加费、OpenRouter 按次费；Provider 报的费用折算成 Credit、走 Provider 级 `reported_cost`（它的 B2-8），本单保留这个声明 | §1.2、§6.1、§7.3、§7.4、A7 |
| [协议客户端](aicc-provider-protocol-client-todo.md) | 目标第 7 条“除 API 类型和协议客户端外都靠配置更新”的通道就是本单；fal 价格地址在它的 P1-11 | §1.2、§7.5 |
| [自定义 Provider 自动探测](done/aicc-custom-provider-auto-probe-todo.md) | custom Provider 默认没有价格（P8）；探测结果写进实例配置，不走订阅；实例规则体也不再带 `revision_seq` | §6.1、§6.4 |
| [AICC 当另一个 AICC 的 Provider](aicc-zone-aicc-provider-todo.md) | 上游 AICC 的价格经 discovery 以 `credit:<上游主机>` 币种到达下游（它的 §4.11），属于本单 §7.4 的第 1 种来源；管理员定价的设计在它和 Credit 那边（N3） | §7.1、§7.4 |

## 16. 实施记录（2026-11-29）

基线 `daf4beaec`（buckyos）、`4229d99`（websdk）。阶段 A 全部和阶段 B 的 B1、B3–B5 已实施；本轮初测时还没有部署，后续本机 Zone DV 见 §16.4.2、官方源上线见 §16.6。B2 上线前，默认信用表里两个官方 DID 的 `keys` 为空，系统仅使用预装配置。

### 16.1 落点

| 部分 | 位置 |
| --- | --- |
| 公共组件 | `src/kernel/config_feed/`（lib + bin `config-feed`），文档 [config_feed.md](../doc/arch/config_feed.md) |
| AICC 接入 | `src/frame/aicc/src/settings/metadata_feed.rs`（预装、两个本机层、`AiccFeedConsumer`、`FeedRuntimeInputs`）；`service/mod.rs` 启动与收敛循环；`service/cloud_update.rs` 已删除 |
| 布局与锁文件 | `src/frame/aicc/driver_metadata/feed.layout.json`、`feed.lock.json`；改 metadata 后在 `src/` 下运行 `cargo run -p config_feed --bin config-feed -- lock frame/aicc/driver_metadata` |
| 收敛 | `runtime/mod.rs`（落后的 Provider 继续可路由、只删新 metadata 不认的模型、30 秒到 30 分钟退避重试、`trial_registry`）；`provider/runtime.rs`（沿用最近一次 discovery、只改逻辑树时只改序号不重建） |
| 价格 | `catalog/pricing.rs`、`provider/inventory.rs`、`driver_metadata/pricing/*.pricing.json`；差异报告 [aicc-config-subscription-pricing-report.md](aicc-config-subscription-pricing-report.md) |
| 逻辑树 | `catalog/logical_tree.rs`、`driver_metadata/logical-tree/default.logical-tree.json`、`service/model_defaults.rs`、`service/logical_tree_registry.golden` |
| 事件 | `service/metadata_events.rs`（`metadata_default_model_changed`、`metadata_model_priced`、`metadata_model_unpriced`） |
| 管理 | AICC `metadata_feed.status` / `metadata_feed.check_now` / `metadata_items.list`；control_panel `config_feed.publishers.get/set`、`config_feed.sources.get/set`（`src/frame/control_panel/src/config_feed_settings.rs`）；`routing.usecases` 加 `default_tree` |
| Desktop | AI Center `ConfigFeedStatusCard.tsx`（取代 `CloudUpdateCard.tsx`）、设置 › 网络与安全 › 配置订阅（`settings/pages/ConfigFeedPage.tsx`）、用途卡片显示默认树的来源 |
| 其它 | `buckyos-api` 类型（`aicc_client.rs`、`aicc_routing.rs`、RBAC）、`node_updater/readers.toml` 的 `config-feed` reader、websdk `src/aicc_client.ts`（已重建 `dist/`）、验收 `test/aicc_test/acceptance/config_feed_*.ts` |

### 16.2 与正文不同的地方（替 owner 定的，请过目）

1. **相对价格的位置**：没有放在 `models[].relative_pricing`，而是 Model Driver 顶层单独的 `relative_pricing` 列表（按精确模型 id）。原因：`patterns[]` 编译时会展开成精确项，为了带价格而加一条 `models[]` 精确项会遮住 pattern 的语义。
2. **价格组按计费单位分**（`token`、`image`、`character`、`audio_second`……），不是 §7.2 草图里的按模态。
3. **结算币种**放在 `ProviderInstanceRules.settlement_currency`（可选）；一个实例匹配到多个币种且没设、或设的币种基准里没有，就是 unknown。同一币种取第一条命中的基准。基准的 `match` 支持 `region`、`workspace`、`account`、`policy_region` 和新增的 `base_url`，不允许按模型 id。
4. **逻辑树 schema**：`overlay.logical_tree` 是嵌套结构（每层一段路径），因为旧的 Rust overlay 会建出 `image`、`vision`、`audio`、`video`、`agent_runtime` 这些目录节点，扁平映射会丢掉它们、registry 就不一致了。引用 `direct_only` 规格、或规格没有任何任务引用，仍然报错；只有引用了 Model Driver 没有声明的规格才忽略并记事件（§8.3 第 3 条）。
5. **信用调整的生效时机**：`reload_local()` 和启动时的重新合成沿用上次拉取时记录的信用，所以信用表的修改只在下一次拉取或 `check_now` 时生效，本机层 reload 不会顺带让它生效。
6. **快照里某一项 `validate_item` 失败**（本二进制支持的 schema）时整份快照拒收；本二进制不支持的 `schema_version` 的项照常保存，合成时跳过。
7. **收敛时没有 discovery 结果**（启动时 Provider 不可达、用的是库存 LKGS）的 Provider，第一次 metadata 收敛仍联网 discovery 一次；之后都沿用最近一次 discovery。最近一次 discovery 结果只在内存里，不落盘。
8. **custom Provider 实例规则里旧的 `revision_seq`**：按“不做兼容”直接拒绝，已有 Zone 里带它的 custom Provider 升级后启动失败（启动失败只影响那一个 Provider），需要重新保存规则。Desktop 规则编辑器已不再写它。
9. **两处 metadata 事件的“来源”**写成“发布者 DID + 发布日期”“预装 + 日期”“本机覆盖 + 层名”，日期按 UTC。

### 16.3 价格：待 owner 决定的两件（详见差异报告）

- **百炼新加坡站误差大**：原静态价是平价或没有缓存价，中国站是阶梯价，比例价沿用中国站结构，典型用量（1 万输入 + 1 千输出）误差 −73% 到 +25%。按 P8 保留了新加坡站的基准条目；另一个做法是删掉它，新加坡站的 Qwen 模型变成 unpriced。
> 现删除吧 

  已删（11-29）：`pricing/bailian.pricing.json` 去掉 `https://dashscope-intl.aliyuncs.com/compatible-mode/v1` 的 3 条基准，新加坡站的 Qwen 模型 unpriced，其它 5 个地区不变；测试 `bailian_singapore_has_no_ratio_price_and_other_regions_keep_theirs`，`cargo test -p aicc` 967 passed，库存 golden 不变。
- **9 个原来没价的模型有了价**：4 个豆包无日期 id、1 个百炼 `qwen3.8-flash` 的别名（同一个模型的别的 id）；另外 3 个用另一个地区的比例得出（MiniMax 国内站的 `speech-2.6-hd/turbo`、国际站的 `image-01-live`），这 3 个接近 §1.3“不从相近模型推价”的边界。
> 好

  保留，不改。
另外：第三方渠道（百炼上的 DeepSeek / GLM / Kimi / MiniMax、方舟上的 DeepSeek / GLM）共 110 行从有价变成 unknown；第一次拉取之前，原来有静态价的 453 行全部 unpriced（§7.6 第 3 条）。golden 已更新（`inventory_snapshots.golden` 178 条，只有 `pricing` 字段变化）。

### 16.4 验证

- `cargo test -p aicc --no-fail-fast -- --test-threads=4`：964 passed，0 failed。三组快照：wire、发现请求不变；库存快照只有价格字段变化（见上）；`revision_seq` 删除没有改变 golden（快照条目里没有这几个字段）。
- `cargo test -p config_feed`：50 passed（含 axum 本地静态服务器上的 build → sign → 拉取端到端、请求不带任何凭据）。
- `cargo test -p control_panel`：251 passed；`cargo test -p buckyos-api --lib`、`cargo test -p node_updater` 通过（数字见最终报告）。
- Desktop：`tsc -b` 通过；AI Center datamodel 测试 44/45，失败的是基线就有的 `custom-provider-rules`“existing builtin provider JSON files can be imported”（不认 `zone-aicc.provider.json` 的 `discovered_variants`）；Playwright `settings.config-feed.spec.ts`、`aicc-usecases.spec.ts` 10/10。
- websdk：`jest tests/aicc_client.test.ts` 21/21，`pnpm build` 通过。
- 验收（`test/aicc_test`）：只做了类型检查和离线自测（173 passed），T1 / T1.5 需要真实 Zone，没跑。

### 16.4.1 11-29 owner 追加：价格和 URL 绑定（P12）

- `pricing_basis[].match` 删除，改为必填的 `base_urls`（`catalog/schema.rs`、`catalog/pricing.rs`）：协议、主机、端口、路径都相同才算（末尾 `/` 不计、主机不分大小写），只有主机第一段可以写 `*`，对应 `{workspace}` 主机名。实例的全部端点（Base URL + 各 operation 的 Base URL）都要在列表里。`matching` 里 `pricing_basis` 的匹配维度一起删除。
- 12 份价格项按 Known Provider 的地址改写：没有地区的写默认地址；GLM、Kimi 只写中国站；MiniMax 中国站、国际站分开；百炼新加坡一组、其它 5 个地区一组（欧洲、日本是 `https://*.<region>.maas.aliyuncs.com/...`）；豆包只写 `/api/v3`（`/plan/` 自然没有价格，原来的 `not */plan/*` 规则不再需要）；豆包语音写 TTS 和两个 ASR 地址。
- 向导（`StepConnection.tsx`）：给已知 Provider 填了非官方地址时提示“官方价格不适用于这里”（9 种语言），判断时 `{workspace}` 主机名按单段匹配。
- 新测试：同一 Provider 指向代理、另一端口、http、`/plan/` 路径、带查询串、多一层主机名时都没有价格；任何一个端点不在列表里也没有价格；价格项里写的每个 URL 必须是该 Provider 的 Known Provider 声明过的地址（`price_items_name_only_official_provider_urls`）。`upgrade_tests` 里检查价格的用例原来用 `https://example.test/v1` 建实例，改为用官方地址（`at_official_url`）。
- 库存 golden 不变（快照样例本来就用官方地址）；`cargo test -p aicc` 966 passed。

### 16.4.2 本机 Zone DV（11-29，test.buckyos.io / devtest）

部署：`uv run buckyos-build.py -s aicc control_panel desktop`，`uv run start.py`（重启了整个本机 Zone）。实例：`codex-proxy`（openai Profile，地址是代理 `https://demo.buckyos.io/cli-proxy/v1`）、`gemini-default`（官方地址）、`fal-default`。脚本和证据在会话 scratchpad 的 `dv/`（`dv_feed.py`、`evidence.jsonl`），没有进仓库。

| 步骤 | 结果 |
| --- | --- |
| 部署前（旧版本） | `codex-proxy` 57 个模型全部带 OpenAI 官方静态价（代理沿用了官方价）；gemini 85/96、fal 4/4 是静态价 |
| 启动 | `generation` = 27（库存原有最大 `metadata_applied_seq` 26 + 1），`startup = recomposed`，3 个 Provider 都收敛到 27、可路由；预装不带价格，三个 Provider 都没有比例价；AICC 日志没有 ERROR |
| 第一次拉取（测试发布者 `did:web:dv-feed.test.buckyos.io`，信用 100，写在 `etc/config_feed/local.json`；完整 `driver_metadata` 58 项，用普通静态 HTTP 服务发布） | `accepted`，`generation` 27 → 28，Provider 收敛到 28；gemini 85/102、fal 4/4 变成 `provider_basis`；**`codex-proxy` 0/57**（P12：代理地址没有官方价）；每个新有价的模型记一条 `metadata_model_priced`，写明发布者和日期；59 个请求（1 个快照 + 58 项）只带 `accept`、`host` 两个头，没有任何凭据 |
| 只改逻辑树的发布（对调 `llm.code` 前两名权重，重新 lock / build / sign） | 只下载快照和改过的那一项（2 个请求）；`generation` 28 → 29，Provider 收敛到 29，库存 revision 和模型数不变；事件“metadata 更新：llm.code 从 gpt-6.1-sol:reasoning-xhigh@codex-proxy 换成 gpt-6.1-sol:reasoning-medium@codex-proxy，来源：did:web:dv-feed.test.buckyos.io 2026-11-29” |
| 把测试发布者信用设成 -1 再拉取 | 新快照被拒（“publisher is not allowed in `aicc` (trust -1)”），用新信用表重新合成：`generation` 29 → 30，比例价全部消失并记 `metadata_model_unpriced`，`llm.code` 换回 xhigh 并记事件；`routing.usecases.default_tree` 回到 `preinstalled` |
| 清理 | 删除 `local.json`，没有订阅地址，生效配置是预装版本 |
| Desktop（`tests/dv/config-feed.spec.ts`，375 px，真实后端） | 通过：设置 › 配置订阅列出两个官方发布者（默认、信用 100、“没有签名公钥，无法验证它的发布”），没有订阅地址；AI Center 配置订阅卡显示“配置版本 30 · 没有启用的订阅地址 · 仅预装配置”；`llm.code` 用途卡片的默认树来源是“预装” |

验收 T1 的 7 条配置订阅用例：第一次跑卡在公共准备 `t1.execution.gateway_mock`——验收夹具里的 custom gemini 用了 `gemini-interactions`，而 11-27 协议客户端重构（`cbd8bbc4f`）以后 custom 实例只能用 `custom_provider_adapters` 里的 `gemini-generate-content`，实例起不来（基线问题，与本单无关）。已改 `test/aicc_test/acceptance/mock_settings.ts`（custom gemini 用 `gemini-generate-content`，Mock 发现里的远端方法改为 `models.generateContent`）和 `acceptance.test.ts` 的对应断言，自测 173 passed。

之后又修了三处，第五次运行 **7/7 通过**（`--case t1.config.config_feed.*`，Mock Provider，零费用）：

1. `config_feed_cases.ts`：v1 从 openai Model Driver 删掉 `text-embedding-3-small` 时没有删它在顶层 `relative_pricing` 里的相对价，AICC 判定整份 Model Driver 自相矛盾、拒收快照（`merge_rejected`）。这是夹具的问题：模型和它的相对价在同一份文件里，要一起删。
2. `config_feed_transaction.ts`：`metadata_items.list` 里被遮住候选的 `reason` 在线上是 `{"reason": "lower_trust"}`（`ShadowReason` 的 serde tag），runner 按字符串比较；改为解析时展开。Desktop 原本就按对象解析，接口不改。
3. **`config_feed` 组件：发布者从信用表里删掉后，下一次拉取时忘掉它**（删除缓存的快照，对象随后被清理，状态和候选里不再出现）；信用设成负数的仍保留缓存和防回退高水位。原来删掉的发布者会一直以 `not_trusted` 候选留在每一项里，每轮验收都留下测试发布者的缓存。新测试 `a_publisher_removed_from_the_trust_table_is_forgotten_at_the_next_pull`；`doc/arch/config_feed.md` §4 已写明。重新部署后一次 `check_now` 就清掉了 DV 和前几轮 T1 留下的 3 个发布者。

DV 结束时 Zone 是干净的：只有原来的 3 个 Provider，生效配置全部来自预装（46 项），只有两个官方发布者，本机测试文件已删除。

### 16.5 没做 / 风险

- B2 官方地址、发布者公钥、首发和调价维护流程已落地，见 §16.6。
- 公网 `cyfs-dir` 首发的验证见 §16.6。§16.4.2 的逻辑树变更与 Provider 收敛验证使用了测试发布者。
- fal 的价格查询仍挂在 `provider_profile_id == "fal"` 上（协议客户端 TODO 的 P1-11）。
- 提交顺序：websdk（`src/aicc_client.ts` + `dist/`）先于 buckyos。

### 16.6 官方源首发（2026-11-29，美洲阿达克时间）

- `45.32.70.190` 上的 systemd 服务 `aimeta-gateway` 已启用，cyfs-gateway 直接监听公网 80/443，`type: cyfs-dir` 发布 `/srv/aimeta/feed`。原 OpenResty 已停用，配置保留。HTTP 返回 308，HTTPS 返回快照与配置项。[稳定通道快照](https://aimeta.buckyos.org/aicc/stable/snapshot.jwt)
- 网关内建 ACME 使用 GoDaddy DNS-01 取得 Let’s Encrypt YR1 正式证书。域名验证与公链验证通过。该区的负缓存为 600 秒，网关在权威 TXT 可见后再等待 630 秒提交验证；ACME 接管续期，签发后两个权威 NS 上的挑战记录均已清理。
- 两个默认发布者各使用一把独立的 Ed25519 密钥，首发由 `did:web:buckyos.org#feed-1` 签名。两把签名私钥的主副本保存在发布机用户的私有目录，另各有一份已与主副本和固定公钥核对的备份，位于源站的 root 私有目录。客户端内嵌两把公钥和订阅根地址。旧客户端可由管理员配置相同的信用表和订阅源，或随包含这些默认值的版本升级。[官方信用表](../src/kernel/config_feed/official-publishers.json)
- 首发快照 `iat=1796023077`，`exp=1798615077`，SHA-256 为 `5218e9a4bba5baa331d4390c945a1c0a88d0dc82aaf7bbf279be896afa4d8e05`。从公网下载的快照和 58 个文件与发布暂存件逐字节一致，通过 `config-feed verify`。包含 15 项 Model Driver、16 项 Provider Rules、14 项 Known Provider、12 项 Provider 价格和 1 棵逻辑树。[调价、重签和公网验签](../doc/arch/config_feed.md#86-官方源验签与更新)
- 使用独立数据目录和客户端内置默认值，通过 HTTPS 实际运行 AICC 的拉取、验签与合成。首次结果为 `accepted`，从 46 项预装、0 项价格变成 58 项、12 项价格，`generation` 从 1 到 2。再次拉取为 `unchanged`，修复项为 0，`generation` 保持 2。此次隔离验证使用空库存构建模型注册表。
- 本机开发 Zone 更新了 AICC 和 Control Panel 并重启。Control Panel 返回官方源 `origin=default`、`stored=null`，通道为 `stable`，间隔为 21600 秒。AICC 生效 58 项，其中 12 项价格，手工复查为 `unchanged`。3 个活跃 Provider 都可路由，`metadata_applied_seq` 与 `generation` 同为 52。
