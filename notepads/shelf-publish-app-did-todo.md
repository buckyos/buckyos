# 在当前 Zone 上架时发布 App DID TODO

状态：2026-12-09 立项；Q1–Q7 已答（按推荐）；同日实施完，未提交，PVE 多 Zone 验收 1–7 通过，第 8 步（demo）未做。实施记录见 §8，其中两处和原方案不同（§8.1）。

源码基线：buckyos `aafc68a37`、buckyos-base `15d3ec5`。

## 0. 要解决的事

12-09 在 demo.buckyos.io 上打开 lurenpluto 的 `bing-daily-widget` 0.4.2（`.pikg`）：界面显示“可信签名”，但“查看安装计划”是灰的，“就绪情况”一行写着“无法核对发布者”，此外没有任何说明。

原因链：

1. 签名人 `did:bns:lurenpluto` 是可信签名，所以安装策略是 `Normal`（[pikg_trust.rs:242](../src/kernel/buckyos-api/src/pikg_trust.rs#L242) `install_policy_for`）。
2. `Normal` 不把包里的 AppDoc 当依据，要求 App DID `did:bns:bing-daily-widget.lurenpluto` 解析为 active 并且可验证（[app_install.rs:388](../src/kernel/buckyos-api/src/app_install.rs#L388) `is_trust_ready`）。
3. 去 lurenpluto 的 Zone 查 `/1.0/identifiers/did:bns:bing-daily-widget.lurenpluto?type=app`，回答是 404 `documentStatus: missing`。
4. 结论是 `TRUST_RESOLUTION_REQUIRED`，Desktop 把按钮置灰（[AppFlow.tsx:91](../src/frame/desktop/src/sysdlg/app_installer/AppFlow.tsx#L91)）。

作者没有办法让第 3 步查得到：

- `buckyos app publish` 和 Desktop“我上架的包”都走 `apps.shelf.publish`。它只把包存进本 Zone 的 Repo，文件头和命令说明都写明不发布 DID（[app_shelf.rs:1-4](../src/frame/control_panel/src/app_shelf.rs#L1-L4)，[app.ts:483](../src/rootfs/libexec/buckyos-tool/cli/modules/app.ts#L483)）。
- Zone 的解析服务对 Zone 内名字的 `type=app` 没有结构化来源，只读 `resolver/cache/<DID>/app/{doc,state}` 这条登记（[zone_did_resolver.rs](../src/kernel/sys_config_service/src/zone_did_resolver.rs) 文件头、`resolve_in_zone`）。没有登记就回答 missing。
- 目前唯一能写这条登记的办法是 sudo 后手写 system_config，只有测试这样做（[app_installer_flow.test.mjs:558](../test/app_installer_test/app_installer_flow.test.mjs#L558) `seedResolverCache`）。

**目标：** 作者在自己的 Zone 上架一个包后，其他 Zone 解析这个 App DID，能得到 active、可验证的 AppDoc。受信签名的包在别的 Zone 能走完安装。

## 1. 现状里能直接用的东西

- **先例：msg-center 发布群 DID。** [group_publication.rs](../src/frame/msg_center/src/group_publication.rs) 用一次 `exec_tx` 同时写 `resolver/cache/<群 DID>/did/{doc,state}`，文档由 OOD 按 Zone 托管签名，写完调用 `invalidate_did_cache`。App DID 照这个做即可。
- **签名能力：** control-panel 启动时已经 `load_device_private_key()`（[main.rs:1601](../src/frame/control_panel/src/main.rs#L1601)），`runtime.device_signer()` 可以直接拿到 OOD 签名器。
- **写权限：** control-panel 属于 `system` 角色（[rbac_config.rs:330](../src/kernel/buckyos-api/src/rbac_config.rs#L330)），可以写 `resolver/cache/*`，不用改 RBAC。system-config 已经对这个前缀的写入记审计日志。
- **对方 Zone 怎么验：** 对方从发布者 Zone 取文档走的是 web provider，属于 `Normal` 档来源（buckyos-base `web_provider.rs:171`），文档必须是 JWT，并且满足下面两条之一（buckyos-base `resolver/verify.rs`）：
  - 由 App DID 的上级（owner）密钥签名；
  - 由该 Zone 的 OOD 签名（Zone 托管，只适用于 Zone DID 的**直接子名字**）。

  两种都会让安装器得到“已验签”，`Normal` 策略下 trust 就绪。
- **文档版本：** AppDoc 没有 `iat` 字段（`AppDocWire` 是 `deny_unknown_fields`），版本按 `exp − 5 年` 推出。`pikg build` 把 `exp` 设为打包时刻 + 5 年（[pikg.ts:96](../src/rootfs/libexec/buckyos-tool/cli/modules/pikg.ts#L96)），推出来的就是打包时刻。
- **对方的缓存：** 对方 Zone 把 missing 缓存 60 秒（buckyos-base `publish_info.rs` `MISSING_STATE_TTL_SECS`）。上架后最多等一分钟就能生效。

## 2. 方案

### 2.1 入口

推荐不新增命令（见 Q1）：`apps.shelf.publish` 在服务端存进 Repo 之后，接着发布 App DID。这样 CLI `buckyos app publish` 和 Desktop“我上架的包”都自动具备这个能力，“上架”的含义也就完整了：包在本 Zone 的货架上，别的 Zone 能核对它的发布者。

同一个包再上架一次（`already_published: true`）也要走发布 DID 这一步。上次 DID 没发出去的，重跑一次就能补上。

### 2.2 发布哪些 App DID

只发布 **App DID 的上级等于本 Zone DID** 的，例如 Zone 是 `did:bns:lurenpluto` 时的 `did:bns:<name>.lurenpluto`。原因：

- 本 Zone 的解析服务只对这些名字有权威；
- Zone 托管签名也只认直接子名字。

另外要求 AppDoc 的 `owner` 等于这个上级 DID，对方安装器会按这一点核对（[app_install_resolver.rs:252](../src/frame/control_panel/src/app_install_resolver.rs#L252)）。

不满足的包照常上架，但不发布 DID，并在返回值里说明原因：

- `not_in_zone`：App DID 不属于本 Zone；
- `owner_mismatch`：AppDoc 的 owner 和 App DID 的上级不一致。

### 2.3 写什么

- **doc：** 同一份 AppDoc JSON，由 OOD 按 Zone 托管签名成 JWT（推荐，见 Q2）。JSON 不改动，`exp` 也不改，保证 AppDoc 对象 ID 和包里的一致。
- **state：**
  ```
  {"document_status":"active","doc_type":"app","document_version":<推出的 iat>,
   "effective_owner":<Zone DID>,"updated_by":"control-panel","updated_at":<秒>}
  ```
- **写入方式：** doc 和 state 用一次 `exec_tx` 写，只写 `app` 槽位，不碰 `did` 槽位。写完对本机 name-client 调用 `invalidate_did_cache(app_did, app)`。

### 2.4 版本只往前走

DID 永远指向本 Zone 发布过的最新版本，规则是按推出的 iat 比较，因为 name-client 也按 iat 定先后：

- **比当前 DID 文档新：** 更新 DID。
- **相同（同一份 AppDoc）：** 不重写，返回 `published: true`。
- **更旧：** 只上架，返回 `older_than_published` 和当前版本号。
- **推出的 iat 比 AppDoc 的 `last_update_time` 早一年以上：** 说明不是 `pikg build` 打的包（Rust 侧 `AppDoc` 构造器默认 `exp` 只有一年，[app_doc.rs:1073](../src/kernel/buckyos-api/src/app_doc.rs#L1073)），推出的 iat 会落在过去，排序就不可靠。这种情况只上架，返回 `exp_not_standard`，提示用 `pikg build` 重新打包。

### 2.5 下架

推荐下架不动 DID（见 Q5）：

- 别的 Zone 上已经装好的副本，升级检查仍能核对；
- 撤销身份（revoked）会让已装副本进入 `IDENTITY_REVOKED`，影响面大，这一轮不做。

### 2.6 返回值和界面

- **返回值：** `apps.shelf.publish` 的返回增加
  ```
  did: { app_did, published: bool, reason?: string, document_version?, current_version? }
  ```
- **列表：** `apps.shelf.list` 的条目增加 `did_current: bool`，标出 DID 当前指向的是哪个版本。做法是读 `resolver/cache/<DID>/app/doc`，比对 AppDoc 对象 ID。
- **CLI：** `app publish` 打印 DID 的结果；`app published` 标出当前发布版本。
- **Desktop“我上架的包”：**
  - 确认框里加一句“上架后，其他 Zone 可以核对这个应用的发布者”（只在 App DID 属于本 Zone 时显示）；
  - 完成提示里写明 DID 是否已发布，没发布时说明原因；
  - 列表里标“当前发布版本”。

### 2.7 安装端的配套

这三项不属于“上架”本身，但不做的话，§0 的场景要么仍然不清楚，要么会出新问题：

- **I1 说明原因。** 就绪结论是 `TRUST_RESOLUTION_REQUIRED` 时，安装对话框要给出一条说明：“发布者还没有在自己的 Zone 上架这个应用，暂时无法核对”。现在的 `issues` 只收目标设备和配置的问题（[AppFlow.tsx:93](../src/frame/desktop/src/sysdlg/app_installer/AppFlow.tsx#L93)）。
- **I2 包和已发布版本不一致。** `Normal` 策略下，安装器用 DID 解析到的 AppDoc，不用包里的（[app_install_driver.rs:397-406](../src/frame/control_panel/src/app_install_driver.rs#L397-L406)），而且 `is_trust_ready` 不比对象 ID。DID 指向新版本以后，别的 Zone 再装旧版本的包，就会按新版本的 AppDoc 做计划，和包里的内容对不上。处理方式见 Q6。
- **I3 DID 还没发布时的受信签名包。** 见 Q7。

## 3. 任务

| 编号 | 位置 | 内容 |
| --- | --- | --- |
| T0 | — | 核实，写代码之前做：<br>① 包内 AppDoc 经 JWT 签名、解出后，`build_named_object_by_json` 得到的对象 ID 等于 `inspection.app_doc_object_id`。<br>② control-panel 的 `device_signer()` 签出的 JWT，能通过 buckyos-base 的 Zone 托管验签（写单元测试，直接调用 name-client 的 verifier）。<br>③ 本 Zone 安装自己的包时（`is_current_zone_subname` 会跳过 zone lock），新写的登记会不会改变本 Zone 的安装行为。 |
| T1 | control-panel 新文件 `app_did_publication.rs` | `publish_app_did(app_doc, app_doc_object_id) -> AppDidPublication`：§2.2 的范围检查，§2.4 的版本比较，签名，`exec_tx`，清缓存，记日志。 |
| T2 | [app_shelf.rs](../src/frame/control_panel/src/app_shelf.rs) | publish（含 `already_published` 分支）调用 T1；list 填 `did_current`；改文件头注释。DID 发布失败不回滚上架，失败写进 `did.reason`。 |
| T3 | buckyos-api | `AppShelfEntry.did_current`；`AppDidPublication` 结构；`reason` 取值做成常量。 |
| T4 | CLI [app.ts](../src/rootfs/libexec/buckyos-tool/cli/modules/app.ts) | `publish` 的说明和输出；`published` 标出当前版本。 |
| T5 | Desktop [ShelfPage.tsx](../src/frame/desktop/src/app/app-service/pages/ShelfPage.tsx)、`data/real.ts` | §2.6 的三处界面；按 Desktop 现有语言补齐文案。 |
| T6 | Desktop [AppFlow.tsx](../src/frame/desktop/src/sysdlg/app_installer/AppFlow.tsx) | I1。 |
| T7 | control-panel 安装器 | I2，按 Q6 的答复做。 |
| T8 | control-panel 安装器 | I3，按 Q7 的答复做；答“保持拦截”则不用改。 |
| T9 | 文档 | `doc/kernel-system-config.md` 和各语言版本中 `resolver/cache` 那一行的写入方，加上“control-panel 上架 App 时”；CLI 参考里的 `app publish`；pikg 发布流程。 |
| T10 | 测试 | T1 的单元测试（范围、版本、签名可验）；`test/app_installer_test` 加“上架后从另一个 Zone 解析”的用例（`seedResolverCache` 留给其他 fixture 用）。 |

## 4. 验收

在 PVE 的多 Zone 环境里做（A、B 是两个 Zone）：

1. A 上架一个受信签名的包。从 B 请求 `curl https://<A>/1.0/identifiers/<App DID>?type=app`，得到 200 `active`，`didDocument` 是 JWT。
2. 在 B 的 Desktop 打开这个 `.pikg`：“查看安装计划”可以点，安装成功。“可信签名”的显示和现在一样。
3. A 上架新版本，DID 指向新版本。A 再上架一个更旧的版本：只上架，返回 `older_than_published`。
4. 在 B 上安装旧版本的包，行为符合 Q6 的答复。
5. A 下架当前版本，DID 不变，B 上已装的副本不受影响。
6. A 上架一个 App DID 不属于 A 的包：只上架，返回 `not_in_zone`。
7. 在 B 上打开一个 DID 没有发布的受信签名包：行为符合 Q7，至少能看到 I1 的说明。
8. 原场景复现（lurenpluto 的 Zone 升级、上架以后，在 demo 上打开同一个包）。这一步要动线上环境，先问 owner。

## 5. 不做，以及不加的机制

不做：

- 向其他 Zone 提供包的内容（Repo 的 `announce`、`serve`）；在别的 Zone 按 DID 直接安装。现在别的 Zone 能核对发布者，但内容仍要靠传 `.pikg` 文件。
- 撤销 App DID（revoked / tombstoned）。
- 发布不属于本 Zone 的名字；DID 历史版本查询；BNS 链上锚定。

不加的机制：

- 不加新命令（Q1 按推荐答复时）；
- 不改 RBAC；
- 不加新的存储，复用 Repo 和 `resolver/cache`；
- 不加后台重试循环，在请求里同步写，失败就重新上架一次。

## 6. 待裁决

**Q1 入口。**
- 推荐：扩展现有的 `buckyos app publish` / `apps.shelf.publish`，上架即发布 DID。
- 备选：另加命令 `buckyos app publish-did <pikg>`，货架和 DID 分开操作。

答：按推荐

**Q2 DID 文档用谁的签名。**
- 推荐：一律由 OOD 按 Zone 托管签名。只有一条路，不依赖包有没有签名、是谁签的；对方 Zone 验出来的结果和 owner 签名一样。
- 备选：包内 `APPDOC.jwt` 的签名人就是 App DID 的上级时原样使用，否则才由 OOD 签。

答：按推荐

**Q3 无签名、自签、Agent 签名的包上架时，是否也发布 DID。** 发布就等于本 Zone 为这个名字下的这份 AppDoc 背书。
- 推荐：发布。名字属于本 Zone，上架又需要管理员（sudo），这本身就是背书。

答：按推荐

**Q4 管理员的 Agent 代为上架时，是否也发布 DID。**
- 推荐：和上架用同一套规则（rule A），不另加限制。

答：按推荐

**Q5 下架时 DID 怎么办。**
- 推荐：不动 DID。撤销以后单独做。

答：按推荐

**Q6 别的 Zone 安装的包和 DID 当前指向的版本不一致时（I2）。**
- 推荐：拒绝，并提示“发布者当前发布的是 x.y.z，这个包不是”。
- 备选：包本身有 App owner 的受信签名时，用包里的 AppDoc。
- 维持现状不可取：会按另一个版本的 AppDoc 做计划。

答：按推荐

**Q7 DID 还没发布（missing）时，受信签名的包怎么办（I3）。** 现在无签名的包反而能装（走 `LOCAL_DEVELOPER`，把包内 AppDoc 当本地依据），受信签名的包却装不了。
- 推荐：签名人就是 App DID 的上级时，和无签名包同样对待，把包内 AppDoc 当本地依据放行；安全等级照样显示“可信签名”，同时提示“发布者还没有上架这个应用”。上架以后多出来的，是别的 Zone 能核对这个应用、以后能撤销。
- 备选：保持拦截，只做 I1 的说明。

答：按推荐

## 7. 风险

- **跨 Zone 验签依赖 OOD 设备文档。** Zone 托管签名要求对方 Zone 能解析发布者 OOD 的设备文档，并确认它是同一 Zone 的 OOD。群 DID 的跨 Zone 解析用的是同一套机制，T0 ② 和验收第 1、2 步会实际验证 App DID 也能走通。
- **版本完全按推出的 iat 排序。** 手工改过 `exp` 的包可能被判成“更旧”。§2.4 的 `exp_not_standard` 只能拦住明显不对的情况。
- **对方的 missing 缓存要过期。** 上架后对方最多要等 60 秒。

## 8. 实施记录（2026-12-09）

三个仓库，都未提交：buckyos、buckyos-base（name-client）、buckyos-websdk（CLI 说明、`doc/modules/app.md` §9）。

### 8.1 和原方案不同的两处

1. **T0 ② 的前提不成立：AppDoc 没有 `id`。** name-client 对普通来源的文档要求 `id`，AppDoc 只有 `did`，所以 OOD 签的 AppDoc 从发布者 Zone 取回时一律报“普通来源的文档缺少 id”。改在 buckyos-base `resolver/revision.rs` `ParsedDocument::parse`：没有 `id` 时取 `did` 当文档主体（协议冻结讨论 §8.3 已经说 AppDoc 按 DID Document 规则发布，补了一句）。design test `zone_custody_signs_app_documents_named_by_did`。**安装方的 Zone 必须用带这个改动的 name-client**（demo.buckyos.io 也一样），否则别的 Zone 仍然验不过。
2. **§1“对方 Zone 怎么验”只对了一半：BNS 对子名字总说 missing。** 对方的 name-client 先问 did:bns 的权威（SN 的 BNS），SN 只认上链的名字，对 `did:bns:<app>.<zone>` 的 `app` 类型回答 404 `documentStatus: missing`（cyfs-gateway `sn_resolver.rs` `resolve_bns_object_doc`）；发布者 Zone 的文档经 web provider（普通来源）取到、验签也通过，但安装器原来按类型状态先判 Missing，于是跨 Zone 永远不是 Active：可信签名包走 Q7 的“本地依据”、提示“发布者还没有上架”，Q6 也永远不触发。
   - 处理（安装器，不动 SN）：权威说 missing、但当前选择是别的来源给出且**实际验签通过**的文档时，当作 Active（control-panel `app_install_resolver.rs` `status_of`）。协议本来就允许这样的文档在权威否定时成为 best；Q7 已经接受“owner 签名的包内 AppDoc 在 missing 时代替”，发布者 Zone 给出的、经 owner 链验签的文档至少同样可信。两处都取不到文档才是 Missing（Q7 不变）。
   - 另一种做法是改 SN：对子名字没上链的自定义类型不下权威结论（回答“没有意见”）。那要发线上 SN，没有做。**请 owner 定用哪一种**，定了改 SN 的话，安装器这条规则可以去掉。
   - 撤销：对方从发布者 Zone 取到的状态是普通来源，不会当作发布状态合并，所以将来做撤销时，跨 Zone 撤销还要另外解决（Q5 本来就说以后单独做）。

### 8.2 落点

- control-panel：`app_did_publication.rs`（新，判断 + 一次 `exec_tx` 写 `resolver/cache/<App DID>/app/{doc,state}` + `invalidate_did_cache`）；`app_shelf.rs`（上架两条路都发布、`did` 返回值、列表的 `did_current`）；`app_install_driver.rs`（I2 `ensure_package_is_published_version`，I3 `signed_by_app_owner`）；`app_installer.rs`（inspect 也带上前门评出的 trust，I3 在 inspect 时就生效）；`app_install_resolver.rs`（§8.1 第 2 条）。
- buckyos-api：`AppShelfEntry.did_current`、`AppDidPublication`、`app_did_not_published::*`、`InstallErrorCode::PublishedVersionMismatch`、`stands_in_for_unpublished_app_did`、`RESOLUTION_WARNING_APP_DID_NOT_PUBLISHED`、`PikgInspection.app_doc_value`（签的是包里原样的 AppDoc，对象 ID 才对得上）。
- Desktop：“我上架的包”确认页的一句说明（只在 App DID 属于本 Zone 时）、完成提示说明 DID 发布了没有和原因、行上“当前发布版本”；安装对话框 I1 的说明（`TRUST_RESOLUTION_REQUIRED` 按 Missing / Unknown 分两种）、Q7 的提示、`PUBLISHED_VERSION_MISMATCH` 的文案（任务失败页也按错误码显示本地化文案）。9 种语言。
- CLI：`app publish` / `app published` 的说明（源在 buckyos-websdk `cli/modules/app.ts`，buckyos 里那份是拷贝）。
- 文档：`doc/kernel-system-config.md`（三种语言）、`doc/system-services.md`（三种语言）、`design/pikg/types.md`、Desktop `UI_DATAMODEL.md`、jarvis 的 `buckyos_dev_release/references/packages.md`（随 Agent 包发布，要重新打包）、websdk `doc/modules/app.md` §9。
- 测试：control-panel `app_did_publication` 4 个、driver 2 个、resolver 1 个；buckyos-api 调整 1 个；name-client design test 1 个；Desktop e2e 新增 3 个、调整 1 个；`test/app_installer_test` 新增“上架发布 App DID、别的 Zone 解析”用例（只做了语法检查，没在真实 Zone 跑）。

### 8.3 验收结果（PVE ssotest，A = alice，B = bob，两台都换成本树的 control-panel）

改前在 B 上复现：A 的可信签名包 `TRUST_RESOLUTION_REQUIRED`，`document_status: Missing`。改后脚本一次跑通 11 项：

| 步 | 结果 |
| --- | --- |
| 1 | 上架即发布，`document_version` = `exp − 5 年`；A 的 `/1.0/identifiers/<App DID>?type=app` 200 `active`，JWT 的 kid 是 `did:bns:ood1.alice#main_key`，没有 `id`；从 B 的 VM 里 curl 同样结果 |
| 2 | B 上 inspect：`trusted`、`OFFLINE_READY`、`Active`、没有提示；安装成功 |
| 3 | 上架新版本 DID 跟着走；再上架更旧的：只上架，`older_than_published`；列表只有新版本 `did_current` |
| 4 | B 装旧版本的包：`PUBLISHED_VERSION_MISMATCH`，“currently publishes 0.1.2; this package (0.1.0)”；B 的缓存 30 秒后才看到新版本，之前说的是上一个版本 |
| 5 | 下架当前版本：DID 不变；B 上已装的不受影响 |
| 6 | 上架 App DID 不属于 A 的包：只上架，`not_in_zone` |
| 7 | DID 没发布的受信签名包：`Missing` + 提示 `app_did_not_published`，可以装，装成功 |
| 补 | A 在自己的 Zone 用 `Normal` 装当前版本（T0 ③） |

没做：第 8 步（动 demo，要先问 owner）；Desktop 在真实 Zone 上的界面（只有 mock 后端的 e2e）；`test/app_installer_test` 的新用例在真实 Zone 上跑。

VM 状态：301、302 的 `bin/control-panel/control_panel` 和 `web` 换成本树构建，原件是 `*.bak-shelfdid`；A 的货架和 `resolver/cache` 里留着 `dvshelf*`、`dvforeign*` 测试包和 DID，B、A 上装着几个 `dvshelf*`、`dvunpub*` 静态应用。

