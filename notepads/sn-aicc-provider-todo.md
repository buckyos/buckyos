# sn-aicc-provider（#920 的 AICC 侧）TODO

状态：2026-12-28 立项，未实施。§8 有两个问题等 owner 答复，正文按建议的做法写。

目标：有 SN 账号的 Zone 激活后不做任何配置就能用 AI。SN 给用户换了 AICC 服务器后，Zone 自动改用新地址。老用户升级后自动换过来。

以 [#920](https://github.com/buckyos/buckyos/issues/920) 的两条评论为准：[精简方案](https://github.com/buckyos/buckyos/issues/920#issuecomment-8129275468)和[更正](https://github.com/buckyos/buckyos/issues/920#issuecomment-8133584524)。**不要照 #920 正文做**，正文围绕 `/api/user/aicc/current` 写，这个接口已经删除。

相关：SN 侧已完成，见[开源 SN 支持 provider.profile](sn-open-source-aicc-profile-todo.md)。充值页的免登录打开见 [My SN Account App](my-sn-account-app-todo.md)。

代码基线：buckyos `fb5722560`、cyfs-gateway `b0add06d`。下文现状都是读码结论，没有实测，注明的除外。

## 1. 为什么要先做

12-28 用 `0.7.1+build261229` 在新版线上 SN 上激活了一个新账号，AI 请求全部返回 429 余额不足。

- 自动添加的还是旧的 `sn-ai-provider-default`，走旧接口。新账号的余额记在分配给它的 AICC 上，旧接口查不到（这一条是读代码推断的）。
- SN 侧给这个账号开通 AICC，22 分钟后仍是 `pending`，原因没查清。**这一层不解决，本 TODO 做完后新用户也只会看到“正在开通”。**

## 2. 现状

- `zone-aicc` 已经能登录另一个 Zone 的 AICC、拉模型、推理（[zone_aicc.rs](../src/frame/aicc/src/provider/builtin/zone_aicc.rs)）。0.7.0 就有。
- 每次调用的地址直接取配置里的 `base_url`，登录地址取配置里的 `login_endpoint`，都是固定值。
- 上一次成功的模型清单会存盘，AICC 重启时发现失败就用它（[load_lkgs](../src/frame/aicc/src/provider/runtime.rs#L906)）。
- 普通 AICC 不检查 token 就对未知方法返回 `Unknown method`，HTTP 状态是 200（[aicc_client.rs:6845](../src/kernel/buckyos-api/src/aicc_client.rs#L6845)）。所以只带 DID 去查询能得到明确回答。
- 调度器每轮都会校正 `sn-ai-provider-default` 的配置（[reconcile_managed_sn_ai_provider](../src/kernel/scheduler/src/system_config_builder.rs#L95)）。用户停用的不动，用户删除的不重建。
- **AICC 只在启动时读一次配置**（[mod.rs:693](../src/frame/aicc/src/service/mod.rs#L693)）。之后只有通过它自己的接口修改时才会重读。`service.reload_settings` 接口有，但仓库里没有找到调用它的代码。调度器改了配置，运行中的 AICC 不知道。
- 上游返回 `credit_insufficient` 时，现在直接算欠费，给 Zone 主人发充值通知。

## 3. 方案

### 3.1 一个地址，两种用途

配置里的 `base_url` 始终是 SN 的地址，不改写。查询得到的地址叫“实际地址”，**和模型清单放在同一个快照里，一起生效、一起存盘**（[ProviderInventorySnapshot](../src/frame/aicc/src/provider/inventory.rs#L747) 加一个可选字段）。

| 用实际地址 | 用配置的地址 |
| --- | --- |
| 登录、拉模型、推理、下载产物 | 成本币种 `credit:<域名>`、价格系数 |
| 上游合同版本的记录 | 判断是不是本 Zone 的 SN |

币种用配置的地址，换服务器后用户设置的汇率才不会失效。

### 3.2 每次刷新先查 profile

所有 `zone-aicc` 实例都查，不只 SN 的。

| 回答 | 处理 |
| --- | --- |
| `ready` | 用返回的 `base_url` |
| `Unknown method`，对方不是本 Zone 的 SN | 普通 AICC，用配置的地址 |
| `Unknown method`，对方是本 Zone 的 SN | SN 版本太旧，报错并重试。不能把 SN 当成 AICC 去登录 |
| `pending`、`switching`、`blocked`、`ineligible` | 记下状态，这次刷新算失败，按现有退避重试。已有的模型清单和地址保留 |
| 连不上、1033、其他错误 | 用上次的实际地址继续刷新。从来没有过就算失败，按退避重试 |

- **只解析一层。** 返回的地址不再查询。返回的三个地址都必须是 https，否则丢弃。
- AICC 重启时 SN 正好连不上，要先从存盘的快照里取出上次的地址，再去登录和拉模型。

### 3.3 设备 token 只发给自己的 SN

`base_url` 的域名和端口与 `ZoneDocument.sn` 一致、并且是 https 时才带设备 token，其他情况只带 DID。这样不用给配置加新字段，用户手工添加自己的 SN 也能用。

`did` 用 `ZoneDocument.owner`。token 的 `sub` 和 `iss` 照 node_daemon 的 [generate_sn_device_credentials](../src/kernel/node_daemon/src/node_daemon.rs#L1286)，把它移到 `buckyos-api` 共用，不要抄一份。

### 3.4 余额不足先重查，再决定要不要通知

切换服务器时，旧 AICC 上的余额会整笔转走，之后的付费请求返回 `credit_insufficient`。

1. `zone-aicc` 实例收到 `credit_insufficient`，或重新登录一次后仍被拒绝时，先重查 profile。同一实例 60 秒内最多查一次，并发的请求共用结果。
2. **地址变了**：刷新这个实例，清掉旧的余额状态。本次请求返回可重试错误，不向新地址重放。
3. **`switching` 或 `pending`**：本次请求返回可重试错误，不发通知。
4. **地址没变，或查询失败**：按现有流程算欠费，通知里的链接用 `recharge_url`。

第 2、3 步要新建错误，不能沿用上游的错误文字。现在会按 “insufficient credit” 这类字样判断欠费（[error/mod.rs](../src/frame/aicc/src/error/mod.rs)）。

### 3.5 自动添加和替换都放在调度器

实例名 `sn-aicc-provider`：

```json
{
  "provider_instance_name": "sn-aicc-provider",
  "provider_type": "cloud_api",
  "provider_profile_id": "zone-aicc",
  "base_url": "https://sn.buckyos.ai/kapi/aicc",
  "credentials": { "session": { "runtime_ref": "runtime://zone-aicc-login" } },
  "auth": {
    "mode": "dynamic_login",
    "login_profile": "zone-aicc",
    "login_endpoint": "https://sn.buckyos.ai"
  },
  "enabled": true,
  "timeout_ms": 600000
}
```

不带 `account`，`zone-aicc` 不接受这个字段。

**老 Zone 的替换放进现有的 `reconcile_managed_sn_ai_provider`**，不放进升级时的数据转换：配置格式没有变，转换步骤不会运行。规则：

- 原来停用的，换成停用的新实例。用户删掉的不重建。用户改成别的协议或登录方式的不动。
- `routing.provider_weights` 里的旧名字一起改成新名字。不改的话，之后在 AI Center 保存权重会报“未知 Provider”。
- 没有 SN 的 Zone 不变。

配套要让 AICC 知道配置变了（C3），否则升级后 AICC 先于调度器启动时，会一直用旧 Provider 到下次重启。

## 4. 任务

### A. AICC：查询和换地址

- [ ] A1 profile 查询：请求、解析、§3.2 的分支。类型直接用 `cyfs_gateway_api` 的 `SnProviderProfileResp` 和 `SnProviderState`。
- [ ] A2 `generate_sn_device_credentials` 移到 `buckyos-api`，node_daemon 和 AICC 共用。AICC 启动时已经读到设备私钥和 Zone 文档（[mod.rs:662](../src/frame/aicc/src/service/mod.rs#L662)）。
- [ ] A3 刷新流程（[build_candidate](../src/frame/aicc/src/provider/runtime.rs#L66)）在登录之前先确定实际地址，写进快照。启动时先取存盘的上次地址。
- [ ] A4 登录改用实际地址的域名（[resolve_dynamic](../src/frame/aicc/src/provider/builtin/zone_aicc.rs#L179)）。换地址后忘掉旧域名的会话。
- [ ] A5 调用改用实际地址：[inference.rs](../src/frame/aicc/src/service/inference.rs#L469) 的 `:469`、`:472`、`:644`、`:2692`。币种和价格不改。
- [ ] A6 只有地址变了、模型清单没变时，也要提交新快照。现在的比较不看地址。
- [ ] A7 在 AI Center 里手工添加 `zone-aicc` 时的校验（`validate_draft`）走同样的查询。
- [ ] A8 `provider.list` 的实例信息加可选字段 `upstream`：`state`、`base_url`、`recharge_url`、`manage_url`、`message`。没有加载模型时也要返回。
- [ ] A9 单元测试：§3.2 每一行、token 只发给自己的 SN、地址和模型一起生效、重启后 SN 不可用、普通 AICC 行为不变。

### B. AICC：余额不足

- [ ] B1 实现 §3.4，位置在记录失败之前（[provider_execution.rs:1848](../src/frame/aicc/src/service/provider_execution.rs#L1848)）。
- [ ] B2 通知的链接用 `recharge_url`，没有时不带链接。Provider 名称写“BuckyOS SN”，现在会显示成“BuckyOS AICC”（[balance_notice.rs](../src/frame/aicc/src/service/balance_notice.rs#L62)）。
- [ ] B3 单元测试：四种情况各一个，加上限频和并发。

### C. 自动添加和替换

- [ ] C1 新激活的 Zone 写入 `sn-aicc-provider`。
- [ ] C2 老 Zone 按 §3.5 替换，更新 [sn_ai_routing.rs](../src/kernel/scheduler/tests/sn_ai_routing.rs)。
- [ ] C3 AICC 定时比较 `services/aicc/settings` 的版本，变了就走 `reload_settings` 现有的加载流程，建议 30 秒一次。SN 域名变更后要重启才生效的问题也一起解决。
- [ ] C4 检查引用旧名字的地方：`grep -rn "sn-ai-provider"`，包括 `test/release_test_plan`、`test/aicc_test`、`design/aicc`。

### D. AI Center

- [ ] D1 `sn-aicc-provider` 显示为“SN Router”，标为系统管理。现在按 `provider_profile_id === 'sn'` 识别（[aicc_mgr.ts:2995](../src/frame/desktop/src/api/aicc_mgr.ts#L2995) 等处），改为按实例名。
- [ ] D2 详情页按 `upstream.state` 显示说明，9 种语言。SN 返回的 `message` 只有英文，用作未知状态的兜底。
- [ ] D3 详情页加“充值”和“管理”，有地址才显示。先直接打开地址，My SN Account App 的 `sn.account.open` 完成后改为调用它。
- [ ] D4 首页的“SN Credit”卡片读不到余额，一直显示“不可用”，改成打开充值页的入口。
- [ ] D5 添加向导里的 SN 入口（Q1）。

### E. 文档和手册

- [ ] E1 `design/aicc/aicc-mgr.md`、`UI_DATAMODEL.md`，以及 `provider.list` 新字段的接口说明和 websdk 类型。
- [ ] E2 手册 `buckyos_admin/references/providers.md`：说明 SN 的 Provider 怎么看状态、怎么排查。
- [ ] E3 核对 [kernel-scheduler.md](../doc/zh_CN/kernel-scheduler.md) 里“托管 Provider”一条。

**顺序**：A → C1 → 在 `ssotest` 上跑通 → B → C2、C3 → D → E。

## 5. 验收

在 `ssotest` 上做，不依赖线上 SN。准备和切换脚本已有，见 [dev_configs/readme.md](../src/dev_configs/readme.md) 的 “AICC Servers of the SN”。

- [ ] 重装 alice，不做任何 AI 配置，能完成一次对话。
- [ ] `switch charlie` 后，alice 下一次付费请求失败并提示重试，随后自动改用 charlie。SN 和 AICC 都不重启，alice 没有收到充值通知。
- [ ] 换服务器前开始的会话能继续对话，模型思考状态来自旧服务器时也不报错。
- [ ] `state switching`、`pending`、`blocked` 时 AI Center 显示对应说明，改回 `ready` 后自动恢复。
- [ ] 停掉 SN 后 alice 继续可用，此时重启 AICC 也可用。先在 alice 的 `/etc/hosts` 写上 bob 的地址，因为 SN 也是这几个 Zone 的 DNS。
- [ ] 用完 alice 的余额，只收到一次充值通知。
- [ ] 换服务器前后，成本币种和用户设置的汇率不变。
- [ ] bob 直接添加 alice 作为普通 `zone-aicc` Provider，行为和以前一样，抓包确认没有带设备 token。对方是 0.7.0 时也要测一次。
- [ ] 从 0.7.0 覆盖升级：启用的换成新实例并可用，停用的仍是停用，删掉的不出现，不用再重启。
- [ ] 没有 SN 的 Zone 没有变化。

线上再做一次：新激活一个账号，从注册到第一次对话成功，并记录开通用了多久。

## 6. 发布前必须满足

老用户升级后，第一次查询就会激活并把余额搬到新服务器，旧通道的额度归零，**搬完不能靠回退版本恢复**。所以：

- [ ] 线上新账号能从 `pending` 正常变为 `ready`。测试账号 `snaicc261229`，由能看线上日志的同事查。
- [ ] 确认第一台启用的 AICC 服务器撑得住老账号成批激活。
- [ ] SN 侧排查出激活归属核实不了的老账号。它们会得到 `blocked`，换过来就没有 AI 可用。
- [ ] 各台 AICC 服务器上的 Provider 实例名一致，否则每次换服务器，用户固定的模型都会失效。
- [ ] 发布说明写明：老用户在用途或路由里固定过 SN 的某个模型，要重新选一次，因为模型名变了。

**前三条没满足时，只发 A、B、C1、C3、D，C2 留到下一版。** 代价是新版 SN 上线后、这一版发布前激活的用户，要等 C2 或手工添加。

## 7. 不做

- AI Center 里不做切换服务器，只在 SN 用户页切换。
- 不在切换期间暂停请求，不自动重放失败的请求。
- 不查询、不显示上游余额，由 My SN Account App 显示。
- 不自动改写用户固定的模型。

## 8. 等 owner 答复

**Q1. 添加 Provider 向导里的 SN 入口怎么处理？** 现在的入口是旧协议加 API Key，新账号用不了。建议保留入口，改成一键添加 `sn-aicc-provider`，不用填任何内容，只在 Zone 有 SN、并且还没有这个 Provider 时显示。这样误删的用户能自己加回来。另一种做法是直接去掉入口，误删后只能手工填 SN 地址。

**Q2. 旧的 `sn` 协议代码什么时候删？** 建议这次只停止自动使用，等 LiteLLM 下线的那一版再删。可能有用户用 API Key 手工加过旧的 SN Provider，现在删会让它们立即失效。代价是 `sn.rs` 约 1600 行代码多留一段时间。
