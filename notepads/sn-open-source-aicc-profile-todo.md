# 开源 SN 支持 `provider.profile` TODO

状态：2026-12-27 立项并实施。A、B、C 的代码都已完成并推送；A 和 C 在 `ssotest` 上实测过，B 只在本机验证过，还没有部署（B4）。§5 中依赖 #920 AICC 侧和线上部署的验收没有做。结果见 §7。

目标：开发者用开源 SN 加几个普通 BuckyOS Zone，就能完整测试 [#920](https://github.com/buckyos/buckyos/issues/920)：激活后自动用上 SN 分配的 AICC，SN 换了服务器后自动改用新地址。整个过程不需要 sn-business。

来源：owner 12-27 对 SN 的划分。开源 SN 让开发者能自搭测试环境；正式后台只管账号和充值，relay、AICC 这些业务服务与开源模块同构，靠配置驱动。

代码基线：cyfs-gateway `6d3746bf`、sn-business `0f246063`、buckyos `4a09e99ea`。下文现状都是读码结论，没有实测。

| 仓库 | 改什么 |
| --- | --- |
| cyfs-gateway | `cyfs-sn` 新增 `/kapi/aicc` 和 `provider.profile`，测试环境的配置生成 |
| sn-business | `sn-auth-db` 把用户的 AICC 分配提供给 `web3_sn` |
| buckyos | `ssotest` 环境的上游 AICC 准备脚本和端到端测试 |

AICC 侧怎么查询、怎么换地址，由 #920 负责，不在这里。

## 1. 关键事实：线上 SN 跑的就是开源代码

线上 `sn_gateway` 把 `/kapi/*` 都交给 `web3_sn`（[sn_api.yaml:53](../../sn-business/src/apps/sn_gateway/sn_api.yaml#L53)），它的类型是 `sn`，实现来自开源的 `cyfs-sn`（[cyfs-gateway-modules/lib.rs:448](../../cyfs-gateway/src/components/cyfs-gateway-modules/src/lib.rs#L448)）。账号数据通过 `auth_db` 配置指向 sn-business 的 `sn-auth-db`。relay 分配已经是这种结构。

**所以 `provider.profile` 只在 `cyfs-sn` 里实现一次，线上和自搭环境用同一份代码，差别只是分配数据从哪里来。**

设备签名校验也已经有了。`require_sn_device`（[sn_authority.rs:72](../../cyfs-gateway/src/components/cyfs-sn/src/sn_authority.rs#L72)）从 token 得出用户，并用 Zone 公布的设备公钥验签。node_daemon 上报设备、查询 `zone.get_info` 都在用它。

因此 [#920 的精简版评论](https://github.com/buckyos/buckyos/issues/920#issuecomment-8129275468)有三处要改，已发[更正评论](https://github.com/buckyos/buckyos/issues/920#issuecomment-8133584524)：

| | 精简版评论 | 更正后（本文） |
| --- | --- | --- |
| 路径 | 由 SN 侧定，例如 `/api/user/aicc` | `https://<sn>/kapi/aicc`，和普通 AICC 一样，网关不用加规则 |
| 签名 | AICC 登录 SN 用的设备 JWT，没有 `aud` | node_daemon 用的设备 token，`aud=sn-device`（[generate_sn_device_token](../../cyfs-gateway/src/components/cyfs-gateway-api/src/sn_client.rs#L351)） |
| 谁验签 | `sn-user-api`，要给“Device JWT 只用于换取 SSO”加例外 | `web3_sn` 已有的校验，不需要例外 |

## 2. 接口

`POST https://<sn>/kapi/aicc`，kRPC 方法 `provider.profile`，参数 `{ "did": "did:bns:alice" }`，token 是上面的设备 token。

返回字段沿用 #920：`state`、`base_url`、`recharge_url`、`manage_url`，未就绪时另有给用户看的 `message`。

- **用户只从 token 得出。** `did` 必须等于这个用户的 Owner DID，不一致就拒绝。
- **没有 token 或验签失败时返回鉴权错误**，不触发任何分配。
- **SN 没有配置 AICC 时返回 `state: "ineligible"`**，不能返回 `Unknown method`。否则 AICC 会把 SN 当成普通 AICC，直接去登录它。
- `base_url` 只在 `ready` 时返回，必须是 https。
- `/kapi/aicc` 上的其他方法返回 `Unknown method`。

## 3. 分配数据从哪里来

`web3_sn` 新增一个可选配置 `aicc_config_path`，指向一个 JSON 文件：

```json
{
  "recharge_url": "https://sn.example.org/billing/ai-token",
  "manage_url": "https://sn.example.org/userinfo",
  "servers": {
    "bob": "https://bob.web3.devtests.org/kapi/aicc",
    "charlie": "https://charlie.me/kapi/aicc"
  },
  "default": "bob",
  "users": {
    "alice": { "server": "charlie" },
    "eve": { "state": "switching" }
  }
}
```

- **自搭环境写 `servers`。** 用户没有单独指定时用 `default`。改文件就是换服务器，不用重启 SN，做法照 `region_probe_config_path`（[RegionProbeConfigPublisher](../../cyfs-gateway/src/components/cyfs-sn/src/sn_server.rs#L129)）。
- **线上不写 `servers`**，只写两个链接，分配从 `auth_db` 查询。
- `recharge_url` 和 `manage_url` 可以不写。自搭环境没有充值页，客户端不显示对应入口。

## 4. 任务

### A. cyfs-gateway

- [x] A1 `SnRpcPath` 加 `/kapi/aicc`，`preferred_rpc_path` 和分发处加 `provider.profile`（[sn_server.rs:391](../../cyfs-gateway/src/components/cyfs-sn/src/sn_server.rs#L391)、`:496`、`:1289`）。
- [x] A2 处理函数：`require_sn_device` 验签，核对 `did`，读取分配，校验 https。
- [x] A3 读取和重新加载 `aicc_config_path`。文件无效时继续用上次有效的内容并告警；从来没有有效内容时返回可重试的错误。
- [x] A4 `SnAuthDB` 加 `get_user_aicc(username)`，默认返回“没有分配”，`RemoteSnAuthDB` 转给远端。配置里有 `servers` 时不查它。
- [x] A5 不升 `SN_AUTH_DB_CONTRACT_VERSION`。启动时要求版本严格相等（[sn_server.rs:2813](../../cyfs-gateway/src/components/cyfs-sn/src/sn_server.rs#L2813)），升了就必须两边同时部署；这个方法缺失只影响 `/kapi/aicc`。
- [x] A6 单元测试：正常返回、`did` 不符、没有 token、伪造设备、未配置、各种未就绪状态、改文件后立即生效。
- [x] A7 更新 [SN-API.md](../../cyfs-gateway/doc/SN/SN-API.md)，并在 [web3-gateway/readme.md](../../cyfs-gateway/src/web3-gateway/readme.md) 写明自搭环境怎么配。

注意部署顺序：`SNServerConfig` 不接受未知字段，要先换程序，再加 `aicc_config_path`。

### B. sn-business

- [x] B1 `sn-auth-db` 提供给 `web3_sn` 一个方法，一次完成“查询当前分配；老账号还没开始时受理激活”。这个判断现在写在 `sn-user-api`（[region_switch.rs:155](../../sn-business/src/apps/sn_user_api/src/region_switch.rs#L155)），移到 `sn-auth-db` 后两个入口共用。
- [x] B2 放开调用权限。`get_user_aicc_current` 和 `accept_legacy_aicc` 现在只允许 `sn-user-api` 调用（[rpc.rs:156](../../sn-business/src/apps/sn_auth_db/src/rpc.rs#L156)），新方法要允许 SN-API 角色，不放开给 relay 和 DNS。
- [x] B3 线上配置加 `aicc_config_path`，写两个链接。
- [ ] B4 先部署 `sn-auth-db`，再部署 `sn_gateway`。

### C. 测试环境

用现成的 `ssotest`（SN 加三个 Zone）：alice 是下游，bob 和 charlie 各当一台 SN 的 AICC 服务器。

- [x] C1 `make_sn_config.ts` 生成 `sn_aicc.json`，默认把用户分配到 bob。
- [x] C2 准备脚本：在 bob 和 charlie 上给 alice 的 Owner DID 建账号，开放 `provider_access`，设置策略和余额，再加一个模型 Provider。步骤参照 [zone_aicc_provider_dv.mjs](../test/aicc_test/zone_aicc_provider_dv.mjs)，那里是 alice 当上游。
- [x] C3 两台上游的 Provider 实例名要一致，否则换服务器后精确模型名会变。
- [x] C4 默认用假厂商，不要求开发者有真实 API key。先看 [mock_settings.ts](../test/aicc_test/acceptance/mock_settings.ts) 能不能直接用。
- [x] C5 确认 `make_config.ts` 生成的 alice 会带上 SN 的 AI Provider，没有就加开关。
- [x] C6 切换脚本：在 bob 上转走 alice 的余额，在 charlie 上充值，再改 `sn_aicc.json`。用来模拟线上切换。
- [x] C7 把用法写进 [dev_configs/readme.md](../src/dev_configs/readme.md)。

A 可以独立完成并用单元测试验收。C 的端到端部分要等 #920 的 AICC 侧完成。

## 5. 验收

- [ ] 只有 cyfs-gateway 和 buckyos 两个仓库时，按文档能搭起环境，alice 不做任何 AI 配置就能完成一次对话。
- [ ] 执行切换脚本后，alice 自动改用 charlie，SN 不重启，alice 没有收到充值通知。
- [ ] 把 alice 设为 `switching`，AI Center 显示 SN 返回的说明；改回 `ready` 后自动恢复。
- [ ] 停掉 SN 后，alice 已接入的 AICC 继续可用。
- [x] 用 bob 的设备 token 查询 alice，被拒绝。
- [ ] 换成 sn-business 的 `auth_db` 后，同一个 `web3_sn` 返回线上的分配，结果与 `/api/user/aicc/current` 一致。
- [x] 老账号首次查询只激活一次，并发查询也一样。

## 不做

- 开源 SN 不做充值、KYC、按地区自动分配，也不做切换界面。换服务器靠改配置。
- 不改现有的 `/api/user/aicc/*`，SN 用户页继续用。

## 6. 已裁决

**Q1. 路径和签名按 §1 的表改（owner 12-27 同意）。** 更正已发到 #920：[评论](https://github.com/buckyos/buckyos/issues/920#issuecomment-8133584524)。

## 7. 实施结果（2026-12-27）

**A 与原计划的差别**
- 读不到分配（文件从来没有有效过、远端没有这个方法、地址不是 https）时返回新错误码 1033 `aicc_profile_unavailable`，客户端应沿用上次的地址并稍后重试。
- 文件每次查询都重读，没有做定时检查，所以改完立即生效。

**C 与原计划的差别**
- C1：bob 和 charlie 自己写成 `ineligible`，否则 bob 会被分配到它自己。
- C2、C6 是同一个脚本 [sn_aicc_env.mjs](../test/aicc_test/sn_aicc_env.mjs) 的 `prepare` 和 `switch`，另有 `state`（改状态）和 `verify`（用真实设备密钥检查 SN）。
- C4：`mock_settings.ts` 不能直接用，它一次写入十几个 Provider，名字还带运行编号。用的是它配套的 `mock_provider.ts`，脚本只加一个名为 `sn-models` 的 Provider。
- C5：原来不会带上，已在 `devenv_config.ts` 给 alice 加 `llm_router`，两个仓库的副本同步改了。
- C6：转余额用线上切换同样的 `credit.export` / `credit.import`。

**在 `ssotest` 上实测过的**
- SN 用新程序和生成的配置启动，`verify` 8 项全过。文件写坏、写成 http、删掉时沿用上次有效的内容，SN 没有重启。
- #920 的 AICC 侧还没有，用临时脚本代替它：查询地址，再手工加成 `zone-aicc` Provider。alice 经 bob 对话成功；执行 `switch charlie` 后余额整笔到了 charlie，经 charlie 对话成功，精确模型名不变。
- 重装 alice 后自带 `sn-ai-provider-default`。它现在仍是旧的 `sn` 协议，要等 #920 改成标准实例。

**B 的结果**
- 新方法是 `sn_auth_db.get_user_aicc {username}`，`web3_sn` 和 `/api/user/aicc/current` 共用。只允许 SN-API 和 `sn-user-api` 调用。旧的两个方法留给还没有升级的 `sn-user-api`。
- 两个链接由 `start_sn_api.ts` 按 `sn_host` 写进 `sn_aicc.json`，文件里没有 `servers`，分配由 `sn-auth-db` 决定。
- 账号停用、激活凭据冲突时，`provider.profile` 返回 `state: "blocked"`，不让设备一直重试。
- owner 12-27 裁决：激活凭据冲突时 `/api/user/aicc/current` 由 503 改为 409 `aicc_activation_conflict`，与接口文档一致。
- 本机用真实的 `sn_gateway`、`sn-auth-db` 和 PostgreSQL 跑通过：老账号首次查询返回 `pending` 并只新增一条分配，就绪后返回地址和两个链接。BNS 用的是桩。
- 新 `sn_gateway` 连旧 `sn-auth-db` 时能启动，`provider.profile` 返回可重试的 1033。

**提交**：cyfs-gateway `89724004`，sn-business `cbe5b484`。

**还没做的**
- B4 部署。先 `sn-auth-db`，再 `sn-user-api` 和 `sn_gateway`。部署后手工核对同一个用户的 `provider.profile` 与 `/api/user/aicc/current` 一致。
- §5 里要靠 AICC 自动查询的四项，等 #920 的 AICC 侧。
- #920 的 AICC 侧发布后，老用户的设备会自动查询，老账号会成批激活并搬余额到第一台启用的服务器。发布前要确认那台服务器的容量。
- `ssotest` 里 SN 也是三个 Zone 的 DNS，测“停掉 SN 后继续可用”之前，要先在 alice 的 `/etc/hosts` 写上 bob 的地址。
