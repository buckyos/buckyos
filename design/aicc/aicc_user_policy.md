# AICC 配额策略、价目表与 Credit

- 需求与裁决：[AICC 用户策略与 Credit 计费 TODO](../../notepads/aicc-user-policy-credit-todo.md)（owner 2026-11-27 定案）；API Token、`provider_access` 与外部调用者（§11）见 [AICC 作为另一个 AICC 的 Provider TODO](../../notepads/aicc-zone-aicc-provider-todo.md)。它取代 [AI Center Quota PRD](../../product/ai_center/AI_Center_Quota_PRD.md) 的额度模型与可见性存放方式；该 PRD 中调用身份、许愿格归属、隐藏资源不泄露、只按错误码判断的部分仍然有效。
- 共享类型与方法名：`src/kernel/buckyos-api/src/aicc_quota.rs`（`policy_methods`）、`aicc_api_token.rs`（`api_token_methods`、Provider 视图、合同版本）；错误码：`aicc_client.rs` 的 `AiccErrorCode`；用量：`aicc_usage_log.rs`。
- 服务实现：`src/frame/aicc/src/`：求值 `policy/mod.rs`、价目表与算价 `policy/pricing.rs`（纯函数）；存储 `storage/policy.rs` + `storage/policy.sql`；方法、准入与扣费 `service/policy.rs`；执行引擎 `execution/mod.rs`（`ChargePlan` 钉在 `PinnedProviderTask.charge`）。
- 本文记录当前实现；行为以代码和测试为准。

## 1. 调用身份与归属

`RuntimeAuthorizer`（`service/identity.rs`）把会话解析成 `AuthorizedCaller`，规则与 Quota PRD §3 相同：

| 会话主体 | 额度归属用户 | 业务 App | 说明 |
| --- | --- | --- | --- |
| User（含 Limited） | 会话 `sub` | 会话 `app` | 读取账户的 UserType 与系统用户组；非 Active 与 `root` 账户拒绝；External 会话没有本 Zone 的 AI 资源 |
| App 实例 | 实例 owner | AppInstanceId 的 app_id | |
| Agent | AgentSpec 的 owner（缓存） | AgentId | Agent 的消耗扣其 owner |
| System / Device | 自身 | 服务名 | 不受策略约束、不扣费，只记用量 |
| System + `on_behalf_of` | 被代表的用户 | 服务名（目前只有 `aiworkspace`） | 只有 RBAC 允许 `obj://aicc/on_behalf_of` write 的主体可以代表 |
| 独立 API Token（`kind: "group"`） | 它自己 `token:<id>` | `system:aicc` | 直接应用所选配额策略。旧版签发给用户组的 token 还继承该组的策略。产物存在签发管理员的 AICC 桶，键前缀 `token-<id>/` |
| 子账号 API Token | token 的所有者 | `system:aicc` | 外部调用者；operator 记 `token:<id>`；要求所有者有效的 `provider_access` |
| 跨 Zone 账号会话（`auth_method = cross_zone_assertion`） | 绑定了对方 DID 的本 Zone 账号 | `system:aicc` | 外部调用者；要求账号有效的 `provider_access`；会话由 verify-hub 只在 target `aicc` 时签发，只含 `aicc` scope |

`ExecutionRequest` / `ExecutionRecord` 带 `principal: Option<PolicyPrincipal>`（用户、UserType（组 token 为空）、调用时的组、子账号 token、是否要求 `provider_access`），System 主体为 `None`。用量的 `operator_id` / `attribution` 不变。

## 2. 策略与求值

策略定义保存名称、来源（`admin` / `user`）、启用状态和 `body`。实体绑定以 `(source, subject)` 唯一标识，引用一个定义的 `policy_id`。同一份定义可应用到多个实体，修改后所有引用随之生效。定义与绑定各有自己的 `version`，修改或删除时传当前版本。删除仍有引用的定义前，应先在实体列表更换或移除此策略。

在 AI Center 的「配额策略」中，从「策略列表」创建定义，选择「添加一条策略」填写规则。在「实体列表」选择「应用一条策略」，先选实体、再选定义。「预览效果」按用户及可选的 App 显示各层策略共同作用的结果。

| 主体 | 写法 | 谁能配 |
| --- | --- | --- |
| UserType 组 | `type:admin` / `type:user` / `type:limited`（Root 算 admin） | 管理员 |
| 系统用户组 | `group:<id>`（必须是已定义的组） | 管理员 |
| 用户 | `user:<id>` | 管理员 |
| App | `app:<app_id>` | 管理员 |
| 用户 + App | `user_app:<user>/<app>` | 管理员；用户本人（只能是自己的 App / Agent / aiworkspace / 用量里出现过的 App，`source = user`） |
| API Token | `token:<id>`（未撤销的 token） | 管理员；子账号 token 的所有者（`source = user`） |

`body`（`PolicyBody`，未写的字段表示这一层没有意见）：

```json
{
  "all_providers": true,
  "price_coefficient": 1,
  "limits": [{ "period": "24h", "unit": "credit", "amount": "20" }],
  "providers": {
    "openrouter": { "visible": "selected_models", "price_coefficient": 1.2,
                    "limits": [{ "period": "7d", "unit": "credit", "amount": "50" }] },
    "local-ollama": { "visible": "all_models", "price_coefficient": 0 }
  },
  "models": { "gpt-6.1-sol@openrouter": { "visible": true, "price_coefficient": 0.5,
              "limits": [{ "period": "5h", "unit": "token", "amount": "200000" }] } }
}
```

- `providers.<p>.visible`：`all_models` / `selected_models`（只有 `models` 里 `visible: true` 的）/ `hidden`；`models.<m>.visible`：`true` / `false`；`all_providers: true` 跟随清单（`false` 视为没有意见）。
- `price_coefficient`：非负；Provider 下的覆盖顶层；模型系数与 Provider 系数相乘；`0` 即免费。App 侧策略不能写系数。
- `limits`：`period` 为 `5h` / `24h` / `7d`，`unit` 为 `credit`（最多 6 位小数）或 `token`（整数），`amount` 为十进制字符串，`0` 禁止使用；同一位置同一 `(period, unit)` 只能有一条。
- 用户自己的 `user_app` / `token:` 策略只能收紧：不能写 `all_providers`、`all_models` 和系数，`visible: true` 只能配合同一 Provider 的 `selected_models`；不能提及自己看不到的资源。子账号 token 的 `token:` 策略（谁写的都一样）不能写系数。
- `provider_access`（布尔）：账号能否签发子账号 API Token、能否被别的 Zone 的 AICC 通过跨 Zone 登录使用。只能写在用户侧三层（`type:*`、`group:*`、`user:*`），按第 1 条求值（组这一层任何一条 `true` 即为 `true`），没有任何一层设置时为关。
- 策略可以引用清单里还没有的 Provider / 模型；`policy.list` 对管理员在 `unavailable_resources` 里标出。

**求值**（`policy::Evaluator`，输入：主体、业务 App、`provider` + `exact_model`）：

1. 用户侧三层 `type:*` < 用户所在的 `group:*` < `user:*`，只看 `enabled` 的策略。每个字段取设了它的最高一层；组这一层多条同时设了，取对用户有利的值（可见优先、系数取最小、同键 limit 取最大）。
2. 可见性：先看模型的 `visible`，再看 Provider 的 `visible`，再看 `all_providers`；全部层都没意见 → 不可见。
3. 系数：Provider 系数和模型系数各自按第 1 条求值，都没有意见为 1.0。
4. limit：以 `(资源, period, unit)` 为键按第 1 条覆盖，不同键全部生效。资源为顶层（`all`）、Provider 下或模型下。用户侧全部计在用户自己的计数器上（组上的 limit 是每个成员各一份）。
5. App 侧依次叠加 `app:A`、管理员的 `user_app:U/A`、用户自己的 `user_app:U/A`，子账号 token 再叠加它的 `token:<id>`：任何一条说不可见就不可见；limit 全部追加（`app:A` 用 App 全局计数器，`user_app` 用该用户该 App 的计数器，`token:<id>` 用该 token 自己的计数器 `LimitCounter::Token`）。
6. 独立 token 直接使用 `token:<id>` 绑定的策略。旧版签发给用户组的 token 还继承 `group:<G>`，其 `token:<id>` 层更具体。额度计入各 token 自己的用户计数器。
7. 与 Provider 实际清单取交集（停用的 Provider 没有清单）。

`Access`（`policy::Access`）是一个调用者的结果：可见的 Provider → 模型，以及其中未定价（§3）的模型。`models.list`、`provider.list`、usage / trace 的隐藏处理、路由预览看“可见”；逻辑路由的候选、直接调用看“可用”（可见且不是未定价）。

新 Zone 首次建库时写入两条默认策略：`type:admin`、`type:user` 各一条 `{ "all_providers": true, "price_coefficient": 0 }`（`storage/policy/catalog.rs` 的 `seed_default_policies`），之后是普通策略，系统不自动恢复；`type:limited` 没有策略。效果是 Limited 以外的用户开箱就能免费使用所有 Provider，包括 scheduler 写入的 SN Provider（`sn-ai-provider-default`）和用 CLI 添加的 Provider；管理员要开始计费时改这两层的系数。从旧版本升级上来的库不补写。一个账户在用户、用户组和用户类型各层都没有获得可见模型时，没有可调用的模型。只创建策略定义不会授予配额。

Desktop 的添加 Provider 向导（管理员）默认把新 Provider 的全部模型开放给 `type:admin`、`type:user`（已经 `all_providers` 的层不用再开），不开放给 `type:limited` 和用户组；Zone 还没有开始计费时（没有非 0 的 `credit_rates`、没有非 0 价格、用户侧策略没有非 0 系数）同时设为免费，只给对它还不是系数 0 的层写 0，否则这些层按价目表付费。管理员在审阅步可以改（`providers/wizard/providerAccess.ts` 的 `defaultProviderAccess`）。

## 3. 价目表与算价

价目表（`aicc_price_entry` + `aicc_price_rate`，修订号 `aicc_state.price_revision`）只有管理员能改，与策略分开：

| 键 | 含义 |
| --- | --- |
| `model:<model_driver_id>:<origin_model_id>` | 与 Provider 无关的模型身份，所有映射到它的 Provider 都用这个价；可以先于 Provider 配置 |
| `exact:<provider_model_id>[:variant]@<instance>` | 某个渠道的例外价；不带 variant 时覆盖该模型的所有 variant；实例已存在时校验模型与 variant 存在 |

条目值是一个 Provider 价格形状的 `Pricing`（`currency` 固定 `CREDIT`，可用 token 各维度、`tiers`、按单位 `unit` + `amount` + `rules` + `addons`、`time_windows`）。**接口里 token 单价按每百万 token**，存储按每 token（`pricing::scale_token_rates`）。`credit_rates` 是币种 → 每单位 Provider 成本折多少 Credit（例如 `{"USD": 100}`），只用管理员写出的币种。

**单价解析**（`PriceList::unit_price`，第一个可用的）：`exact:`（先带 variant 再不带）→ `model:`（要求该清单模型映射到了 Model Driver）→ Provider 成本 × `credit_rates[币种]`（列表时看清单价格的币种或 Provider rules 的 `reported_cost` 币种；调用时看钉住的 Provider 价格或上报费用）→ 无价格。

**状态**（`PriceList::state`）：系数乘积为 0 → `free`；条目价格全为 0、或汇率为 0、或 Provider 价格全为 0 → `free`；有价 → `priced`；否则 `unpriced`。**没有价格不等于免费**：`unpriced` 的模型对这个调用者不可用，`models.list` 照常列出（`credit_price.state = "unpriced"`），逻辑路由不选它，直接调用返回 `resource_not_permitted`，`details.reason = "unpriced"`。

**一次 usage 的扣费**（`PinnedCreditPrice::charge`）：`credit = 价格(usage) × Provider 系数 × 模型系数`，四舍五入到 1e-6 Credit，存为整数（micro-Credit）。价格按 Credit 条目时用 `PinnedPricingSnapshot::completion_cost`（与 Provider 成本同一套代码）；按汇率时用这次的 Provider 成本（上报费用优先），币种必须与汇率的币种一致。上报费用是协议客户端写进 `usage.reported_cost` 的数，币种只取 Provider Rules 的 Provider 级 `reported_cost` 声明（openrouter 为 USD，zone-aicc 为 `credit:{host}`）；没有声明的 Provider 只按 token 等用量计，不按货币金额另算。算不出金额（usage 缺价格需要的维度，或按汇率时 Provider 没给出成本）记 `unpriced`、金额 0。Credit 与 Provider 成本是两套数：usage 两个都存，路由的成本评分、`max_estimated_cost` 和 `not_pricier` 的价格比较只看 Provider 成本。

## 4. 准入与扣费

**准入**（`PolicyService::evaluate_call`，只读，不写数据库）在推理入口对选中的模型做一次（`precheck`；被拒绝且用途配置了“不可用时”策略时，对算出的备选再做一次），并在每次上游尝试前再做一次（`AdmissionPort::admit`）：

1. 不可见 → `resource_not_permitted`（不带资源身份）。
2. 钉价（`pin_price`）：Credit 条目在这时用请求参数匹配 `rules`（`call.pricing_context`）；系数乘积不为 0 而没有价格 → `resource_not_permitted`（`reason: "unpriced"`）。
3. 每条适用的 limit 读计数器当前窗口（没有窗口或窗口已到期为 0），`used >= amount` → `quota_exhausted`。token limit 只约束 token 计量的调用（`llm`、`decision`、两种 embedding），其余调用只受 Credit limit 和余额约束。
4. 本次可能付费（`needs_payment`：系数乘积 > 0 且价格是 Credit 条目或汇率 > 0）且余额 ≤ 0 → `credit_insufficient`。
5. 通过后返回 `ChargePlan`：尝试 id、任务、用量事件 id、归属用户、业务 App、operator、准入时刻、当时的 `type:*` / `group:*`、钉住的价格与两个系数、要累加的计数器作用域（只包括有 limit 引用的）。它随 `PinnedProviderTask.charge` 持久化，所以调用中途改价目表或策略不影响这次扣费，恢复执行也算出同一个数。

没有预算估算、没有预占：余额很少时的并发调用或一次大调用可以把余额扣成负数、把窗口扣过头（owner 裁决）。

**扣费**（`AdmissionPort::settle` → `AiccStorage::settle_charge`，一个事务）：先锁（或建）用户的账户行，然后：

- 没有这次尝试的扣费记录 → 插入 `aicc_credit_charge`（`attempt_id` 唯一），余额减去金额，按准入时刻把 Credit 与 token 加到每个钉住的计数器上。
- 已有记录且状态是 `unknown_usage`、这次带来了真实 usage → 改成实际金额一次，余额和计数器同步补扣。
- 其余情况（重复结算、服务重启后再结算）不变。

结算的来源：成功（`finish_success`，先算 Provider 成本再结算）、启动失败但上报了 usage、结果未知（超时、断连、恢复时找不到结果：`unknown_usage`，金额 0）。明确失败且未消耗（Provider 没接受）不写记录。管理员与用户都照扣，要豁免就在策略里把系数设为 0。

**窗口**（从首次使用起算）：每个“计数器 + 资源 + 周期”一行（`aicc_quota_counter`）。没有活动窗口时，下一次扣费的准入时刻就是新窗口起点，长 5h / 24h / 7d；到期后等下一次使用。结算时：准入时刻落在这一行的窗口内（即使此刻已到期）→ 累加；早于窗口起点（上个窗口里准入、结算前新窗口已开）→ 不计入任何窗口，余额照扣；晚于窗口结束或还没有这一行 → 以准入时刻开新窗口。新建 limit 时同作用域同周期已有窗口就沿用其用量，没有就从下一次使用开始计，不追溯。

## 5. Credit 账户

- 每个用户一个余额（`aicc_credit_account.balance_micro`，可以为负）；没有行的用户余额为 0，新用户不赠送。组 API Token 是独立的账户 `token:<id>`：`credit.recharge` / `credit.adjust` / `credit.account.get` / `credit.ledger.list` 的 `user_id` 都接受它，`credit.account.list` 列出所有未撤销的组 token（`label` 是 token 的名字）。子账号 token 没有余额，扣所有者的余额。
- 充值与调整是 `aicc_credit_entry`（`request_id` 唯一）；扣费是 `aicc_credit_charge`。余额行与它们在同一事务里维护。账本永久保留，Usage 明细清理不影响余额。
- `credit.recharge { user_id, recharge_id, amount, note?, external_ref? }`：`amount` 为正的十进制字符串；`recharge_id` 是幂等键，同号同参（含 note、external_ref）返回原记录（`replayed: true`），同号不同参返回 `idempotency_conflict`；成功即已持久入账。超时后用 `credit.recharge.get { recharge_id }` 查。
- `credit.adjust { user_id, adjust_id, amount, note }`：带符号、不为 0、必须写备注，用于退款、冲正、补扣 `unpriced` / `unknown_usage`。
- 权限：充值、查询充值、调整检查 RBAC `obj://aicc/credit/recharge` 的 `write`。默认策略只给 `admin` 角色；“Admin 名下的 App”不因此获得权限。操作人记为用户，经 App 时为 `<user>@<app>`。

**支付网关接入**（AICC 之外）：网关是管理员安装的 App 或服务，负责下单、收款、把钱换算成 Credit 数量。管理员在 `system/rbac/policy` 尾部给它加一行 `p, app:<gateway_app_id>,obj://aicc/credit/recharge,write,allow`（系统服务写 `system:<service>`）。收到支付成功回调后，用订单号作 `recharge_id` 调 `credit.recharge`，`external_ref` 记网关名、订单号、实付金额与币种（AICC 只保存）；网络失败就用同一个 `recharge_id` 重试或先 `credit.recharge.get`；退款时调 `credit.adjust`（负数）。AICC 不认识货币、不做汇率。

### 5.1 迁到另一个 Zone 的 AICC

用户换区域时（[sn-business#62](https://github.com/buckyos/sn-business/issues/62) 方案 A），SN 把这个用户在旧区域 AICC 的余额、账本和用量搬到新区域。两边按 DID 认人：`did` 对应本 Zone 的哪个账号，先看 native login 绑定，再看 `users/<id>/doc` 里的 DID；找不到就是参数错误。组 API Token 的账户不迁移。

- `credit.export { did, transfer_id?, cursor?, limit? }`（旧区域）返回一页 `CreditExport { did, source_zone, user_id, exported_at_ms, balance, transfer?, records, next_cursor? }`。`records` 先是分录（`type: "entry"`：充值、调整、转移），再是扣费（`charge`），最后是用量事件（`usage`），每类按时间升序；`limit` 默认 500、最多 1000，`next_cursor` 为空就导完了。每条记录的 `origin_zone` 是写下它的 Zone，本地写的填本 Zone 的 DID。`balance` 是导出时的余额。
- 带 `transfer_id` 时先转走余额：锁账户，写一条 `transfer_out` 分录（`request_id = transfer_id`，金额是余额的相反数，余额归零）。`transfer.amount` 是转走的数量，欠款时为负，欠款也一起转走。同一个 `transfer_id` 再调返回原来那笔，不再扣；余额为 0 时不写分录，也没有 `transfer`。`transfer_id` 和已有的充值单号、调整单号相撞返回 `idempotency_conflict`。
- `credit.import`（新区域）的参数就是导出的一页，原样转发。导入的记录保留原 ID、金额和时间，`origin_zone` 记来源（来源就是本 Zone 时为空）。它们只是历史，不改余额。
  - 已有的 `entry_id`、`event_id` 跳过。扣费有本地记录或内容相同也跳过；导入过的扣费内容变了（旧区域后来结算了 `unknown_usage`）就更新。
  - 分录的 `request_id`（充值单号等）被本 Zone 别的分录占用，或用量的 `task_id` 撞上本 Zone 的用量时，不导入，列在 `conflicts` 里。
- 页里带 `transfer` 时写一条 `transfer_in` 分录（`request_id = "<transfer_id>:in"`），余额加上 `amount`。同一笔转移再导入时返回 `transfer_replayed: true`，同号不同金额返回 `idempotency_conflict`。响应是 `{ user_id, inserted, updated, skipped, conflicts, transfer?, transfer_replayed, account }`。
- 导入的用量事件改记到本 Zone 的账号，去掉 `idempotency_key`，不带调用时的 `type:*` / `group:*`，所以按用户组的统计不含迁来的历史。导入的扣费没有 `pricing_json` 和 `usage_event_id`。策略、limit 计数器、API Token、个人音色都不迁移。
- 权限：两个方法都要 `obj://aicc/credit/recharge` 的 `write`，外部调用者不能用。

SN 的做法：

1. 在新区域建好和这个 DID 绑定的账号。
2. 生成一个 `transfer_id`，循环调用：旧区域 `credit.export { did, transfer_id, cursor }`，把整页交给新区域的 `credit.import`，直到没有 `next_cursor`。每页都带同一个 `transfer_id`。中断后用同一个 `transfer_id` 从头重跑：转出不会重复，已导入的记录会跳过。
3. 导完以后，支付回调改发新区域。导入的充值保留单号，同一单号在新区域重试时返回原记录，不会重复入账。
4. 旧区域余额归零以后，有价格的调用被拒，免费模型仍能用；要全部停掉，由 SN 禁用旧账号。迁移时还在途的调用晚到结算，会把旧区域的余额扣成负数。导出期间到账的充值也一样：转出之前到的随余额转走，之后到的留在旧区域。所以迁移后用一个新的 `transfer_id` 再跑一遍扫尾，晚到的扣费、欠款和充值会一起搬过去。
5. 换回原区域走同一套流程。原区域自己写的记录按原 ID 跳过，只导入在另一个区域发生的部分。

## 6. 错误码

| `AiccErrorCode` | 含义 | `details` |
| --- | --- | --- |
| `resource_not_permitted` | 不可见；或逻辑路由没有可用候选；或模型没有价格而调用者要付费；或外部调用者的账号 `provider_access` 已关 | 不可见时没有；未定价时 `ResourceUnpricedDetails { reason: "unpriced", provider_instance_name, exact_model }`；`provider_access` 关闭时 `ProviderAccessDeniedDetails { reason: "provider_access_disabled" }` |
| `quota_exhausted` | 某条适用 limit 当前窗口已用满（含 amount 为 0） | `QuotaDenialDetails { provider_instance_name, exact_model, blocking: [{ policy_id, source, subject, resource, period, unit, used, amount, reset_at_ms? }], reset_at_ms }`；`reset_at_ms` 只在所有阻断 limit 都会自己恢复（amount 不为 0、有窗口）时给出 |
| `credit_insufficient` | 本次可能付费且余额 ≤ 0；与 Provider 账户的“余额不足”无关 | `CreditInsufficientDetails { balance, provider_instance_name, exact_model }` |
| `quota_unavailable` | 策略、价目表、余额或计数器读不到；可重试，不当成不限 | `QuotaUnavailableDetails { scope, occurred_at_ms }` |
| `attribution_unavailable` | 无法确定额度归属用户 | 不变 |

这些码（`is_policy_refusal`）和其它 AICC 错误一样，以 kRPC 的详细错误发出（`code` + 整个 `AiccError` 作为 `data`），客户端只按 `code` 分类。只有额度归属用户本人和管理员看到详情；群成员、许愿格协作者只看到通用提示（OpenDAN、AIWorkspace 的文案层负责）。

## 7. kRPC 方法

方法名见 `policy_methods`，请求 / 响应类型同名于 `aicc_quota.rs`：

| 方法 | 参数 | 权限 |
| --- | --- | --- |
| `policy.catalog.list` | `scope: mine \| manage` | 返回 `definitions` 与 `assignments`，按 `policy_id` 可查引用实体。`manage` 需管理员，`mine` 只列相关绑定及可见定义 |
| `policy.definition.upsert` | `name, enabled, body, policy_id?, expected_version?` | 新建时省略 ID 和版本。管理员维护管理定义，用户维护自己的收紧策略。更新时校验所有已绑定实体 |
| `policy.definition.delete` | `policy_id, expected_version` | 有编辑权限且引用已清空 |
| `policy.assignment.upsert` | `subject, policy_id, expected_version?, source?` | 按 §2 主体表检查，更新已有绑定须带版本 |
| `policy.assignment.delete` | `subject, source, expected_version` | 有绑定编辑权限，移除该实体的引用 |
| `policy.list` | `scope: mine \| manage` | `mine`：作用于本人的策略（管理员策略只读）与本人的 `user_app` 策略；`manage` 需管理员。非管理员看不到策略里自己看不到的 Provider / 模型 |
| `policy.get` | `policy_id` | 管理员或相关用户；带变更记录（非管理员只有自己的策略有） |
| `policy.upsert` | `draft { source?, subject, enabled?, body }`, `expected_version?` | 按 §2 主体表；新建不带版本，修改必须带当前版本（不符返回 `settings_revision_conflict`） |
| `policy.delete` | `policy_id, expected_version` | 删除旧接口所定位的主体绑定，审计保留 |
| `policy.effective` | `user_id?, app_id?, draft?` | 本人；管理员可指定任意用户。每个可见模型的可见来源、系数来源、Credit 价格与状态、适用 limit 与窗口、余额；带 `draft` 时另给 `added` / `removed`（可用模型的增减）、`affected_users`、`caller_loses` |
| `policy.status` | `app_id?` | 任何能用 AICC 的会话（含受限会话）：余额、limit 状态、`near_limit_count` / `exhausted_count`（80%） |
| `price.get` | — | 所有人；非管理员只看到与自己可见模型有关的条目，管理员另有 `credit_rates` 与 `unpriced_models` |
| `price.update` | `expected_revision, upserts, deletes, credit_rates?` | 管理员（设置写权限） |
| `credit.account.get` | `user_id?` | 本人；管理员可指定 |
| `credit.account.list` | `group?` | 管理员；全部账户（含没有账户行的，余额 0） |
| `credit.ledger.list` | `user_id?, start_time_ms?, end_time_ms?, cursor?, limit?` | 本人；管理员可指定。充值、调整、扣费按时间倒序 |
| `credit.recharge` / `credit.recharge.get` / `credit.adjust` | 见 §5 | `obj://aicc/credit/recharge` write |
| `credit.export` / `credit.import` | 见 §5.1 | `obj://aicc/credit/recharge` write；外部调用者不可用 |
| `api_token.create` | `name, policy_id, kind, expires_at_ms?, user_id?` | 选已启用且兼容的定义。`group` 为管理员签发的独立账户，`sub_account` 扣所属用户的余额。个人签发需要有效的 `provider_access`。签发与策略绑定在同一事务内，响应只返回一次 `api_key` |
| `api_token.list` | `group_id?, user_id?, include_revoked?` | 管理员看全部；用户只看自己名下的 |
| `api_token.revoke` | `token_id` | 管理员；子账号 token 的所有者 |

兼容接口 `policy.list/get/upsert/delete` 中的 `policy_id` 标识主体绑定。按主体修改共享策略时，服务为该主体单独保存定义，其他实体继续使用原定义。早期客户端可继续使用 `api_token.create {name, group_id}` 或 `{name, user_id?}`。新界面创建的 Token 会在列表里返回当前 `policy_id`，撤销时移除其策略引用。

`policy.effective` 另给 `provider_access` 与它的来源 `provider_access_from`。`models.list` 的每个模型带调用者的 `credit_price`（`ModelCreditPrice`：状态、来源、条目、Credit 价格、汇率、两个系数）；管理员 `view: "manage"` 时每个模型另有 `accessible`（可见）与 `usable`（可用）；`view: "provider"` 返回 Provider 视图（§11）。

## 8. 存储

`STORAGE_SCHEMA_VERSION = 10`（`storage/mod.rs`）。首次建库创建空策略目录。版本 4、5 的每条 `aicc_policy` 记录迁移为一条以原主体命名的定义及其绑定，保留原 ID、版本、内容和启用状态。版本 3 按原升级路径清理旧额度规则并保留用量历史。版本 6 到 7 只给用量表加计量维度的列（版本 3、4、5 升级时一并加上）。版本 8、9 加个人音色的表和列。版本 10 给 `aicc_usage_event`、`aicc_credit_entry`、`aicc_credit_charge` 加 `origin_zone`（§5.1），版本 3 到 9 升级时一并加上。node_updater 允许服务自行升级版本 3 到 9，并校验版本 10 的表结构。

| 表 | 内容 |
| --- | --- |
| `aicc_policy_definition` | 可复用的配额策略定义、启用状态与版本 |
| `aicc_policy_assignment` | 主体及其引用的定义，`UNIQUE(source, subject)` |
| `aicc_price_entry` / `aicc_price_rate` | 价目表条目（每 token 存储）/ Credit 汇率 |
| `aicc_credit_account` | 余额缓存（micro-Credit） |
| `aicc_credit_entry` | 充值、调整与转移（`transfer_out` / `transfer_in`）；`request_id` 唯一；迁入的记录 `origin_zone` 是来源 Zone |
| `aicc_credit_charge` | 每次上游尝试一条；`attempt_id` 唯一；`pricing_json` 存钉住的价格与系数（迁入的记录没有）；迁入的记录 `origin_zone` 是来源 Zone |
| `aicc_quota_counter` | 每个作用域 + 周期一行：窗口起止、已用 Credit 与 token |
| `aicc_quota_audit` | 策略、价目表、Credit 的变更审计 |
| `aicc_usage_event_subject` | 用量事件在调用时的 `type:*` / `group:*`，`usage.query` 的 `user_group` 分组与 `user_groups` 过滤用它（只对管理员开放）；组成员后来变化不改历史 |
| `aicc_api_token` | API Token：种类、组或所有者、名字、密钥的 sha256、签发人、有效期、撤销时间、最后使用时间（每个 token 每分钟最多写一次） |

`aicc_usage_event` 的 `credit_micro` / `credit_status`（`charged` / `free` / `unpriced` / `unknown_usage`）是该任务最终那次尝试的扣费；`UsageAggregate` 增加 `credit_total` 与 `credit_complete`（有 `unpriced` 或 `unknown_usage` 时为 false）。

## 9. 调用方

- websdk：`AiccClient` 的 policy / price / credit 方法（`AICC_POLICY_METHODS`，迁移是 `exportCredit` / `importCredit`，没有 CLI）、API Token 方法 `apiTokenCreate` / `apiTokenList` / `apiTokenRevoke`（`AICC_API_TOKEN_METHODS`）与 `providerView()`、`aiccRefusalOf`；CLI `buckyos ai policy | policy-effective | policies | prices | credit | credit-ledger | credit-recharge | credit-recharge-get | credit-adjust | token create|list|revoke`（`token create` 只在这一次输出 `bkai_…` 和两个 base URL；组 token 的充值用 `credit-recharge --user token:<id>`）。
- `buckyos-agent`：`ai_quota` 输出余额与 limit 状态（`policy.status`）；AICC 失败输出 `error_code` 与 `details`。
- xllm（Rust `agent_tool` 与 TS）：拒绝映射为 `ProviderFailure::Refused { code }`（`quota_exhausted`、`credit_insufficient`、`resource_not_permitted`、`attribution_unavailable`），不重试；`quota_unavailable` 为临时错误。
- OpenDAN：拒绝的 Turn 以 `error.kind = "ai_quota"` 结束；私聊向 owner 发 `ai_credit_insufficient_owner` / `ai_quota_limited_owner` / `ai_resource_not_permitted_owner`，群聊只发 `ai_quota_limited`。
- AIWorkspace：拒绝映射为子码 `AI_QUOTA_EXHAUSTED` / `AI_CREDIT_INSUFFICIENT` / `AI_RESOURCE_NOT_PERMITTED` / `AI_ATTRIBUTION_UNAVAILABLE`，协作者只看到通用文字。
- Desktop：AI Center › 配额策略 / 价目表 / 点数页面，Usage 的 Credit 列与按用户组，Models / Playground 的价格标记与拒绝说明，首页余额与 limit 提示，Add Provider 的开放范围；策略编辑器用户侧三层的“允许对外使用”（`provider_access`）、`token:<id>` 策略，AI Center › API Token 页面（管理员选择配额策略签发独立 token，查看与撤销全部 token；用户自己的子账号 token 在 `provider_access` 打开时出现），点数页列出组 token；点数页的账本显示转出、转入和迁入记录的来源 Zone；Users & Agents 新建账号时的“对方 DID”和账号详情里的 DID 绑定；Add Provider 的“BuckyOS AICC”（对方 Zone 免密钥 / endpoint + token），价目表的 Credit 汇率接受 `credit:<host>` 币种。

## 10. 已知限制

- 不预占：并发或大调用可以把余额、窗口扣过头（预期行为）。
- 准入在每次尝试前读一次策略、价目表、计数器与余额（SQLite 内的小表），不做缓存。
- 进程在准入之后、`set_running` 持久化 binding 之前崩溃时，这次尝试没有扣费记录；已持久化 binding 的任务在恢复时会以真实 usage 或 `unknown_usage` 结算。
- 一个任务只有一条用量事件，记在实际执行的模型上（由“不可用时”策略切换而来时带 `fallback_from`）；失败但已上报 usage 的尝试有扣费记录，但不单独出现在 usage 明细里（这类失败不会触发切换）。
- 未代表他人的 System / Device 主体不受策略约束、不扣费。
- 用户目录除 Agent owner 外不缓存，每次准入读取 system-config。
- 外部调用者（§11）的请求内容进入本 Zone：小请求的原文进 TaskMgr，trace 与用量也有记录，管理员都能看到（Q11 记为已知风险）。
- API Token 泄露后任何人都能消耗它的 Credit（组 token 消耗它自己的余额，子账号 token 消耗所有者的余额）；靠撤销、有效期、`token:` 策略收紧和 limit 兜底。
- 请求体在验证 token 之前整段读入（最多 32 MiB），对外开放后是外部可以消耗服务内存的地方。

## 11. 对外提供：外部调用者

经 API Token 或跨 Zone 登录来的调用者是“外部调用者”（另一个 AICC，或用标准协议的其他软件）。`AuthorizedCaller.external` 标出它们，规则是：

- **Provider 不做路由**：只能调用精确模型的 typed 推理方法；`helper.*`、`route.resolve`、用途表、管理方法、`provider.list`、`policy.effective`、`price.get`、`credit.ledger.list`、`api_token.*` 一律 `policy_denied`。精确模型本来就不走“不可用时”策略和 fallback。
- **不流式**：`execution_mode = stream` 返回 `unsupported_execution_mode`。
- 能用的还有 `models.list`（普通视图与 Provider 视图）、`cancel`、`policy.status`、`credit.account.get`、`artifact/open`。
- 子账号 token 和跨 Zone 会话每个请求都检查 `provider_access`（`check_provider_access`），准入时再查一次：关掉后已签发的 token、已登录的会话立即不能用，token 不删除。组 token 不看这个开关。
- **不能链**：对外部调用者，Provider 视图、普通 `models.list` 和执行都排除 `provider_profile_id = "zone-aicc"` 的模型；Provider 视图对任何人都排除它们。
- 响应的 `cost` 与 `usage.cost` 是这次给这个账户扣的 Credit（`currency: "CREDIT"`），去掉 `usage.reported_cost`。
- `artifact/open` 接受 `{ "obj_id": … }`：只读调用者自己的调用产出的产物（按 `aicc_artifact_scope` 的租户与用户核对），否则一律“不存在”。也接受 API Token（`Authorization: Bearer`）。
- **产物由使用方保留，推理只是缓存**（owner 2026-11-28）：做 Provider 的 AICC 承诺把产物保留 outputs 桶的保留期（7 天）；下游 AICC 不拷贝，把它们记成上游 `artifact/open` 的 URL，按需读取。调用方完成推理后要尽快把结果拉回自己的桶（Agent 用 `buckyos-agent` 的结果交付；普通 App 的显式接口待做）。

**API Token**：`bkai_<16 位十六进制 token_id>_<64 位十六进制密钥>`，AICC 自己签发和校验，不经过 verify-hub。kRPC 请求把它放在 `sys[1]`，HTTP 入口放在 `Authorization: Bearer`。校验时先按 token_id 查行，常量时间比较 sha256，再看撤销与有效期；通过策略签发的 token 需要有效的策略绑定。旧版签发给用户组的 token 还要求该组存在，子账号 token 要求所有者是 Active 账号。API Token 只能用于 `authorize_opened` 的方法，其余方法拒绝。

**Provider 视图**（`models.list { view: "provider" }` → `AiccProviderView`）：`contract_version`、`revision`（模型与价格变化时变化）、每个调用者“可用”（可见且不是未定价）的精确模型：`exact_model`、`provider_model_id` 与 `variant`、`model_driver_id` + `origin_model_id`（原厂身份）、`api_types`、每个 API 类型的执行模式、`capabilities`、`canonical_fields`、视频事实、调用者的 `credit_price`、可用状态（Provider 停用或被标为故障时为 `unavailable`）。

**合同版本**：`AICC_CONTRACT_VERSION`（`aicc_api_token.rs`），0.7.0 发布时为 1。调用方可在 kRPC 参数里带保留参数 `aicc_contract_version`，`AiccServerHandler` 取出后不进 DTO；AICC 按 `service/contract.rs` 的表去掉该版本之后才有的响应字段（版本 1 时表为空）。0.7.0 发布后，推理方法、Provider 视图、`artifact/open` 与协议服务端只增不改；管理方法不在承诺内。
