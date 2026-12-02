# PIKG 设计冻结 + 安装器与界面实施 TODO

日期：2026-12-01。状态：**立项，未实施**。同日 owner 给了一份设计清单（原文和逐项对照在 §1.1），本单已按它补充。§9 的 Q1–Q15 等 owner 答复；不等答复就能做的任务在 §5 第 0 步。

涉及仓库：

- buckyos：`buckyos-api`（`pikg.rs`、`app_doc.rs`、`app_install.rs`、`ext_tools*.rs`）、control_panel（Installer、staging、Agent 模板、ext_tools）、scheduler、node_daemon、aiworkspace、opendan / lib_opendan、Desktop、OpenDAN WebUI、文档与手册。
- buckyos-websdk：`cli/modules`（`pikg*`、`app`、`skill`、`ext_tools`、`aiws`）与 SDK 的导出。
- BuckyOSApp：打开 `.pikg`（U11，放不放进这一轮见 Q10）。

源码核对基线：buckyos `f19eb238d`、buckyos-websdk `94360f1`、BuckyOSApp `1ecc55b`（都是 main）。文中的行号以这几个提交为准。

来源：

- 12-01 对 pikg 类型、安装器和最早设计的 review。“最早设计”指《BuckyOS App 安装协议规范 Draft v0.4》（提交 `bb214be3c`，2026-07-16，`.pikg` 第一次出现的那一版），下文写作 v0.4。
- 全部结论来自读代码，没有运行过任何东西。§2 里的事实我读过对应代码；标【转述】的来自并行调查的报告，我只抽查过其中几条，实施前由 T0 确认。

用词：

- **包**：一个 `.pikg` 文件。
- **类型**：AppDoc 的 `app_type`。
- **落地**：包的内容进入它起作用的地方（AppSpec、Agent 模板登记、AgentRoot、控件库、节点的 tools 目录）。
- **落地方**：负责落地的服务。
- **App 类**：`web`、`dapp`。走七阶段 Installer，产生用户的 AppInstance。
- **非 App 类**：`agent`（模板）、`agent_skills`、`aiws`、`ext_tools`。
- **前门**：control_panel 的 `apps.staging.*`、`apps.inspect`、`apps.submit`。
- **系统选择器**：`sysdlg/select`，Zone 文件为主、本机在选择器里。

## 0. 结论先行

1. **冻结三样东西：容器、类型清单、类型登记表。** 容器（ZIP + AppDoc + `PACKAGE_META` v1 + 子包 payload）和类型清单现状已经稳定，冻结就是把现状写成规范，并收掉 §3.1 的七处不一致。类型登记表（每种类型的作用域、落地方、谁能装、记录、升级、卸载）现在没有成文，各落地方各做各的，是这次要补的。
2. **各类型 payload 里的清单不冻结。** `aiws-manifest.json`、`component.json`、`ext-manifest.json`、skill 的 front matter 由落地方自己带版本号演进，规则是只增不改。AIWS 的清单已经到第 4 版并且还在加能力，冻结容器不应该卡住它。
3. **不新加统一机制。** 不做“统一落地器”接口，用一张登记表加六条共同规则（§3.5）约束各落地方。新增类型 = 登记表加一行，并满足这六条。另一种做法（所有类型都从后端前门提交）列在 Q5。
4. **v0.4 里没做的，这一轮不实现**：公开的部分包、Load / Import 分离、包级签名与 Packager、分享 / 商店、经济模型与安装证明、Hybrid 应用（§3.8）。其中收录人和付费是 owner 专门问到的：§3.11、§3.12 写明它们以后挂在哪里，结论是容器不用为它们改。
5. **安装器的核心可用，缺的在外围。** 七阶段状态机、计划指纹、Scheduler CAS、staging 都已实现，并且比 v0.4 严格。要补三层：
   - 权限模型的六处缺口（S 组），前提是 owner 先定“谁能装什么”（Q3）。
   - 语义：“完成”只表示配置已发布、升级后不能回退、目标节点不核对（I 组）。
   - 各落地方自己的缺陷（X 组）。
6. **界面是最大的缺口：Desktop 上没有任何一处能真的安装、升级、卸载、启停一个 App。** 安装对话框的检查、计划、确认、提交全部接在 mock 上，真实的只有“上传并检查”和“跟踪一个已有任务”。Agent 模板和扩展工具包的导入也只有 CLI。
7. **建议一个入口：打开任何 `.pikg` 都进同一个安装对话框，按类型分到各自的确认页**（§3.6，U3、U4）。现在没有任何地方为 `.pikg` 登记打开方式，文件管理器里它是“其他”类型，双击进预览。
8. **PIKG 的 reader 有五份、writer 有三份，收成 TypeScript 一份（websdk，浏览器可用）和 Rust 一份（`buckyos-api`）。**
9. **按手机用户评估。** 选包以 Zone 为主；从 Zone 选的包不应该先下载到手机再传回去（AIWS 和 Skills 页现在都是这么做的），要让服务端直接读（I7）。
10. **这一版没有发布者验签，第三方包实际上只能用 `LOCAL_DEVELOPER` 策略装。** 冻结时如实写明，并定下界面上怎么称呼这件事（Q4）。
11. **owner 清单里的基本格式和现在的实现不一样。** 清单写的是“dir object 加打包全部 named object”，也就是 v0.4 的对象闭包形式。现在的子包是一整个 `tar.gz`，包里没有 DirObject。v1 冻结哪一种，是这次最大的决定（Q11）。
12. **清单里有四样东西现在没有**：aiws 的数据源包、素材包、模板分类，以及工作流类型。模板分类这一轮做（N2）；数据源包和素材包先出定义（Q14）；工作流按清单放下个版本。清单里没有 `ext_tools`，它是现有类型，归到哪个领域见 Q15。
13. **大小限制有，但不在格式里，在各落地路径里，而且互相不一致**：App 和扩展工具包实际上限 1 GiB，aiws 包 256 MiB，skill 包大约 750 KiB（§3.10）。

## 1. 目标与范围

owner 的要求（2026-12-01）：

| 编号 | 要求 |
| --- | --- |
| G1 | 基于现状冻结 pikg 的设计。 |
| G2 | 推动安装器的实现。 |
| G3 | 推动相关界面的实现。 |

我对范围的理解（不对请纠正，§8 第 1 条）：

- 冻结以代码现状为准，不回到 v0.4。v0.4 里没做的不因为冻结而补做。
- “安装器”包括非 App 类的四条落地路径，不只是七阶段 Installer。
- “相关界面”是 Desktop 的安装对话框、App Service、设置里的扩展工具、Add Agent 向导的模板、AIWS 的扩展对话框，以及 OpenDAN 的 Skills 页。

不在范围：

- 发布者签名的签发、托管与 BNS 发布闭环。
- 应用商店。Desktop 的 Market 页现在是 5 张写死的卡片，本单不动。
- 多节点调度一致性。
- App 的 Settings 保存、Docker 与跨节点诊断（[App Service PRD](../product/app_service/BuckyOS_App_Service_PRD.md) §10 的后几项）。

### 1.1 owner 的设计清单（2026-12-01，原文）

```text
- pikg设计冻结
  - 基本格式
    - meta json
    - dir object
    - package all named object
    - meta.jwt
  - 问题
    - 是否有大小限制？
    - 是否考虑了收录人的利益
    - 是否考虑了付费的逻辑？
  - 类型
    - dapp
      - web-app
      - app service
        - 要处理升级
    - agent
      - agent template
        - 要处理升级
      - skills
      - 秘密花园模版？
        - 就是web-app
      - 画报模版
        - 有特殊定义的标准的aiws模版
    - aiws
      - 3种控件
      - 数据源
      - 模版
        - 有分类
        - 工作区模板（带完整的工作流权限组定义）
      - 素材包
    - 工作流(下版本）
```

逐项对照。“现状”一列都是读代码得出的。

| 清单里的项 | 现状 | 本单怎么处理 |
| --- | --- | --- |
| 基本格式：meta json | `APPDOC.json` | 一致 |
| dir object、package all named object | 不是这样。子包 payload 是一整个 `<子包>.tar.gz`，PackageMeta 的 `content` 指向这个文件的 chunk id。包里没有 DirObject，也不带文件级的对象和 chunk。容器支持 `objects/<objid>.json` 附加对象，但没有生产者。对象闭包的形式（`objects/` 加 `chunks/`）现在只出现在 aiws 模板里（在 payload 内部）和 `.bcanvas` | Q11 |
| meta.jwt | reader 认 `APPDOC.jwt`，只解码不验签；CLI 不产生；安装协议 §2.3 定义的却是另一种形式（detached envelope） | Q1，建议按清单保留 jwt |
| 是否有大小限制 | 有，不在格式里，在各落地路径里，互相不一致 | §3.10 |
| 是否考虑了收录人的利益 | 没有实现，只有两个空壳 | §3.11、Q12 |
| 是否考虑了付费的逻辑 | 没有实现 | §3.12、Q12 |
| dapp / web-app | `app_type: web` | 一致 |
| dapp / app service，要处理升级 | `app_type: dapp`。升级就是提交新版本：没有回退，“完成”不等实例起来 | I6、I9、I11、Q6 |
| agent / agent template，要处理升级 | 有一部分：开了自动更新的 Agent 会重建 runtime；文件按三方比对同步，Agent 自己改过的保留；模板里去掉的文件不删；钉住版本的 Agent 不更新，也没有手动更新的入口 | XA4、XA6 |
| agent / skills | `agent_skills` | XS 组 |
| agent / 秘密花园模板，就是 web-app | 花园是 `web` 应用，靠 App 名 `garden-<name>` 和 `web/garden.json` 识别；AppDoc 的 `categories` 只有 `["web"]` | N1、Q13 |
| agent / 画报模板，有特殊定义的标准 aiws 模板 | `paper` 包，两个模板。标准分散在模板条目的 `meta`（`kind: "reading"`、`mode` 等）和手册 `topic_desk/references/paper.md` 里；服务不读 `meta` | N2、N3 |
| aiws / 3 种控件 | 有（§2.2） | 一致 |
| aiws / 数据源 | 数据源现在是工作区里数据实体的 `source` 属性，同步程序是 Agent 的 `sync.*` 任务。包不能单独带数据源：清单只允许 `controls` 和 `workspace_templates`。带 Source 的数据实体可以随模板走（只有 owner 能引入），同步程序不随包走 | N4、Q14 |
| aiws / 模板有分类 | 没有分类字段。同一个模板，新建工作区和往已有工作区加画布两种用法都能用 | N2 |
| aiws / 工作区模板（带完整的工作流权限组定义） | 有：管理者导出的模板带 `permissions.json`（组、条目、宏绑定）。`ext.create_from_template` 新建工作区时加载它，`ext.add_from_template` 不加载 | N2，补文档 |
| aiws / 素材包 | 没有。清单里没有这一类；控件自带的 `assets` 和模板里的 chunk 都不是独立的素材 | N5、Q14 |
| 工作流（下版本） | 没有这种类型 | N6，不进 v1 |
| （清单里没有）`ext_tools` | 现有类型，落到每个节点 | Q15 |

“工作流权限组定义”我理解成按流程里的角色分的权限组。理解错了请纠正。

## 2. 现状

### 2.1 类型与安装路径

| `app_type` | 子包键 | 作用域 | 入口 | 落地与记录 |
| --- | --- | --- | --- | --- |
| `web` | `web` | 用户，每人一个 AppInstance | `apps.submit`，七阶段 | Scheduler 提交、node_daemon 部署；`users/{owner}/apps/{app_id}/{spec,install}`、`system/app_registry` |
| `dapp` | `script`、`amd64_docker_image`、`aarch64_docker_image`（schema 还留了 Windows / macOS 原生键） | 同上 | 同上 | 同上 |
| `agent` | `agent`，可带 `agent_skills` | 用户的模板库；每个 Agent 再由系统构造一个 runtime App | `apps.submit` 分流为模板登记；创建 Agent 时按模板重打一个包，以 `SYSTEM_INTERNAL` 加自动确认安装 | `users/{owner}/agent_templates/{app_id}`；内置模板在 `system/install_settings.agent_templates` |
| `agent_skills` | `agent_skills` | 单个 Agent | CLI 或 Skills 页在客户端解包，调该 Agent 的 `skills.install_plan`、`skills.install` | AgentRoot 的 `cmd_skills/`、`plan_skills/`、`goal_skills/`；`.meta/skills.json` |
| `aiws` | `aiws` | 用户的库，Agent 用主人的库 | `apps.submit` 分流到 aiworkspace `ext.install`（`installer` 模式）；Desktop、CLI、Agent 直接调（`dev` 模式） | 库（`library.sqlite` + 桶），每个用户每个包只留一个版本；进工作区还要再 `ext.import` 或按模板创建 |
| `ext_tools` | `ext_tools_<os>_<arch>`，五个平台 | Zone，落到每个节点 | `ext_tools.import` 或 `app.publish` 进 Repo，管理员 `ext_tools.set_desired`；种子包不经 Repo | Scheduler 投影到 `NodeConfig.ext_tools`，node_daemon 装到 `$BUCKYOS_ROOT/tools`；`system/ext_tools/desired/<id>`、`nodes/<node>/ext_tools/<id>` |
| `service` | 无 | — | 不可安装 | 只是系统内置服务的发布元数据，没有 `.pikg` |

`agent_skills` 只在 TypeScript 一侧是类型（`pikg_protocol.ts:1321`），Rust 的 `AppType` 没有它（`app_doc.rs:40`）。

### 2.2 `aiws` 包里有什么

清单顶层只允许两类内容（[library.rs:64](../src/frame/aiworkspace/store/src/library.rs#L64)）：

- **控件** `controls`，1 到 256 个，三种 kind：
  - `declarative`：一份 JSON，由宿主解释渲染。
  - `html`：HTML / CSS / JS，在同源 iframe 里通过 `window.aiws` 运行。
  - `composite`：把真实 Block 排进具名 slot 的容器。
  - 每个控件的 `component.json` 还能声明属性、数据绑定、事件、动作、依赖、给 Agent 的自述；composite 在清单第 4 版加了 `projections`、`media`、限时可见的 slot。
- **模板** `workspace_templates`，最多 32 个（清单第 3 版起）：所选画布加数据的快照，用法是新建工作区（`ext.create_from_template`）或往已有工作区加画布（`ext.add_from_template`）。画报包 `paper` 是只有模板的包。

宿主自带、不能通过包扩展的：`mindmap`、`todo`、`calendar`、`pdf-frame`、连接线、手写，以及全部布局算法。

### 2.3 容器

现行规范在 [doc/pikg/format.md](../doc/pikg/format.md)，内容与代码基本一致：ZIP / ZIP64，entry 是 `APPDOC.json` 或 `APPDOC.jwt`、`PACKAGE_META.json`（`@schema=buckyos.pikg.package-meta.v1`）、`<sub_pkg_name>.tar.gz`、`objects/<objid>.json`；entry 数上限 4096，AppDoc 1 MiB，其他 metadata 单个 8 MiB、合计 64 MiB。

与 v0.4 的差别：没有 `chunks/` 和 `assets/`，payload 是整个 `<子包>.tar.gz`；`APPDOC.wt` 被明确拒绝，换成了 `APPDOC.jwt`。

v0.4 的原话是“pikg = App Document + 包内的 Package Meta + 结构化对象 + 非结构化内容 / chunk”，内容按 Object ID 或 Chunk ID 独立验证。owner 清单里的“dir object、package all named object”说的是这个形式。现在的实现只保留了前两样是对象：AppDoc 和 PackageMeta 有对象 ID，子包内容是一个不透明的压缩文件，只有整个文件的摘要。后果是升级时子包整个重传，不能按文件去重，也不能只取一部分。

签名的现状：

- 安装协议 §2.3 定义了 detached Ed25519 envelope，并有 golden fixture。
- reader 接受的是 `APPDOC.jwt`，只解码 claims，不验签。
- CLI 不产生任何签名。
- 包里“带不带已签名 AppDoc”这个信息在生产构建里不保留（`pikg.rs:904-907` 只在测试编译）。

### 2.4 前门与七阶段 Installer

RPC：`apps.staging.finalize|status|release`、`apps.inspect`、`apps.plan.recompute`、`apps.submit`、`apps.install.confirm|retry|cancel|status`、`apps.upgrade.check`、`apps.upgrade`、`apps.uninstall`、`apps.start|stop|restart`、`app.publish`。

已经做好的：

- Resolve、Inspect、Acquire、Verify、Prepare、Deploy、Activate 每阶段落盘，有幂等键，可取消、可恢复。
- 确认绑定计划指纹；Scheduler 用 CAS 提交 Registry、AppSpec、InstallRecord。
- `PikgReader` 自己扫中央目录查重复 entry、拒绝符号链接、限制 metadata 大小、重算对象 ID。
- staging 绑定主体、Zone、用途，带任务租约。
- 卸载按 data_policy 处置应用声明的桶。

缺口（任务编号见 §4）：

| 事实 | 落点 | 任务 |
| --- | --- | --- |
| 提交、确认、重试都不要求管理员，也不校验 sudo。策略里只有 `SYSTEM_INTERNAL` 要管理员，`LOCAL_DEVELOPER` 任何用户可自选 | `app_installer.rs:2219` | Q3、S5、I4 |
| `NORMAL` 策略要 resolver 的权威证据。公开的签名发布闭环没有完成，所以第三方包实际上只能用 `LOCAL_DEVELOPER` 装 | `app_install.rs` `is_trust_ready` | Q4 |
| 类型分流在确认之前：Agent 模板和 aiws 包在核对 `approved_plan_fingerprint` 之前就返回了 | `app_installer.rs:3998-4027`，核对在 `:4099` | S4、I1 |
| `app.publish` 任何登录用户可调，入参是 control_panel 所在节点上的目录 | `app_installer.rs:2160` | S1 |
| AppDoc 的 `container_param`、`start_param` 原样成为容器的启动参数。它们在 `apps.inspect` 的计划里，但不在可改的安装参数里；CLI 的确认摘要不打印 | `app_install_deployer.rs:268`、`node_daemon/src/app_loader.rs:2096`、websdk `app.ts:1411` | S2、I10 |
| “安装完成”只表示 NodeConfig 已发布，不等实例启动 | `scheduler/src/install_plan_executor.rs:371-434` | I6 |
| 升级完成时立刻解绑旧版本的包；降级被拒绝。新版本起不来时没有回退的路 | `app_install_deployer.rs:175-181` | Q6、I9 |
| 客户端给的 `target` 不与节点信息核对；缺省取 `devices/` 下第一个有 info 的设备 | `app_install_driver.rs:495-511`、`:1723` | I2 |
| 确认记录的 `approved_by` 写的是 owner，不是确认人 | `app_install_engine.rs:755` | I3 |
| staging 上限每个主体 1 GiB、每个 Zone 2 GiB；每次打开包都整包重算 SHA-256，一次安装约 8 到 10 次 | `app_staging.rs:31-32`、`pikg.rs:629` | I8 |
| 服务端不抓 URL；ObjectId 来源只认本地已有内容 | `app_install_driver.rs:421-491` | 维持，见 §7 |

### 2.5 非 App 类的四条路径

**ext_tools**

- `ext_tools.import` 只有管理员能调、只接受 staging handle，但不核对清单的 `platforms` 和子包键是否一一对应（`ext_tools_mgr.rs:34-48`）；`app.publish` 那条路核对了（`app_installer.rs:1463-1472`）。
- 目录只看 Repo 里 pinned 的记录，按清单的 `id` 和版本选包，不看发布者（`ext_tools.rs:613`）。
- 一条期望记录解析失败时，Scheduler 当它不存在（`ext_tools_projection.rs:19-25`），节点随后卸载来源为 Desired 的那个包（`node_daemon/src/ext_tools.rs:130-134`）；同时 control_panel 的 `status`、`plan`、`set_desired` 全部报错。
- 种子包只有 node_daemon 读，目录和计划看不到：对只有种子的包做启用会得到“不在 Repo”。
- 节点装包只读本机 named store（`node_daemon/src/ext_tools.rs:521-524`）。别的节点怎么拿到 Repo 里的内容没有查清。
- payload 没变而 `pikg_digest` 变了时，节点每一轮都重装，状态却显示 Active（`ext_tools_install.rs:831`）。

**agent_skills**

- 服务端不打开 `.pikg`。客户端解包后把文件用 base64 放进 kRPC 请求（`opendan/src/home.rs:417`）。请求体上限是 1 MiB（buckyos-base 的默认值，opendan 没有覆盖），客户端却放行到 64 MiB，所以文本超过大约 750 KiB 的包过得了客户端、过不了服务端。
- 身份是 `<kind>:<skill 名>` 加客户端给的包名字符串。包名相同就直接覆盖，不比版本，也不需要 `replace`；新版本里去掉的 skill 留在 Agent 上（`lib_opendan/src/skills.rs:1156-1170`）。
- 授权是 owner 或 root。owner 名下不是 Agent 的 App，它的 token 也算 owner（`opendan/src/service.rs:613`，测试写明是有意的）。
- 删除一个替换过内置 skill 的包以后，内置的那份要等 Loader 下次启动才回来；Agent 钉住模板版本时不回来（`rootfs.rs:275-327`、`loader.rs:168`）。
- 只有点名的 work skill 的 `SKILL.md` 正文会冻结进会话；`references/`、plan skill、goal skill 都是现读。

**agent 模板**

- 登记要求信任和完整性就绪，但不绑定确认（见 §2.4）。
- 没有删除模板的 RPC。
- 模板更新后，开了自动更新的 Agent 重建 runtime App；同步只增改不删，模板里去掉的 skill 留在 Agent 上。
- 创建 Agent 时的内部安装是 `SYSTEM_INTERNAL` 加自动确认，模板 AppDoc 的 `permissions`、`service_config_tips` 原样进入构造出来的 AppDoc（`agent_mgr.rs:761`）。
- `buckyos pikg init` 没有 Agent 模板这一种，要手写 `dapp_meta`。

**aiws**

- 两种模式对包做的校验相同，都只校验内容。`installer` 模式只有 control_panel 能用，信任由 control_panel 在上游判断；`dev` 模式是任何用户往自己的库里装（`aiworkspace/server/src/ext.rs:18-23`）。
- 库的规则（`library.rs:276-291`）：同版本同内容返回 `satisfied`；同版本不同内容拒绝；版本不同就替换，不比高低。内容摘要只覆盖各控件和模板的 digest，不含 AppDoc 的字段。
- `read_pikg` 按 ZIP 头里声明的大小做上限检查，读的时候没有上限（`library.rs:173-177`）。
- `ext.add_from_template` 只要求 `structure` 权限，以 internal 加 import 提交，包里的 HTML 控件因此得到 `trusted`（`template.rs:463-470`、`:644`，`core/src/types.rs:2088-2097`）。这和 11-13 定的“HTML 只在写入者能管理时才 trusted”（权限 TODO 的 Q32）不一致。
- `buckyos app install x.pikg` 对 aiws 包每次都要先 `app fetch --plan`：它没有 AppSpec，CLI 一直认为“未安装”（websdk `app.ts:612-617`）。

### 2.6 界面

| 界面 | 真实可用的 | 还是 mock，或没有 |
| --- | --- | --- |
| App Service 首页 | 应用卡片（`apps.list`、`apps.status`） | 草稿和任务条来自 mock store，真实模式下恒为空 |
| App Service 安装页 | 本机选包，上传，`apps.staging.finalize`，`apps.inspect`，显示检查结果 | 以一句“请用 CLI 安装”结束（`InstallWizard.tsx:311`）；“继续”只有 mock 能点亮；Personal Server 是 3 个写死的样例；标识和链接输入只有 mock |
| App Service 详情页 | 分享策略、可用性、App 登录 | 启停接在 mock store 上，真实模式恒禁用；没有升级和卸载；Settings 只读 |
| 安装对话框 `sysdlg/app_installer` | 按 `task_id` 跟踪已有任务（`apps.install.status`、`apps.install.cancel`） | 检查、计划、sudo、提交、重试、恢复全部在 mock store；真实模式下 `identifier` 入口直接报 `PIKG_BRIDGE_REQUIRED`；目标节点用样例节点校验 |
| 设置 > 扩展工具 | 状态、计划、启用、停用、升级、在线项下载 | 没有导入 `.pikg`，空状态提示用 CLI；页面自己不查管理员（只藏了导航项，后端有检查） |
| Add Agent 向导 | 列模板、创建 Agent | “安装其它模板”只是一段 CLI 命令的说明；没有模板的更新和删除 |
| AIWS 扩展对话框 | 库到工作区的引入、升级（含迁移）、导出到库 / 文件夹 / `.pikg`、导入 `.pikg`（系统选择器，`dev` 模式）、按库里的模板新建工作区 | 没有库的卸载；没有“按模板往已有工作区加画布”；库只显示一个版本 |
| OpenDAN Skills 页 | 选包（系统选择器）、计划对话框、安装或替换、禁用、删除、草稿 | 包在浏览器里用手写代码解析；计划没带上页面当前选的 runtime |
| 文件管理器 | — | `.pikg` 是“其他”类型，双击进预览，没有打开方式 |
| 分享对话框 | 认出 `.pikg` 并提示它是应用包 | 按钮只打开 App Service 首页，不带文件 |
| BuckyOSApp | — | 没有 `.pikg` 的任何处理；`buckyos://` 只接受 `app.open` |

control_panel 里 Desktop 没有调用方的方法：`apps.submit`、`apps.plan.recompute`、`apps.install.confirm`、`apps.install.retry`、`apps.upgrade.check`、`apps.upgrade`、`apps.uninstall`、`apps.start|stop|restart`、`apps.staging.status`、`app.publish`、`ext_tools.catalog`、`ext_tools.import`。aiworkspace 的 `ext.uninstall`、`ext.add_from_template` 在 Desktop 也没有调用方。

两个会影响界面方案的事实：

- 嵌入的 Web App 只能拉起 `sysdlg/select`，拉不起安装对话框（`WebAppFramePanel.tsx:24`）。
- 用系统选择器选 Zone 里的文件时，AIWS 和 Skills 页都是把文件读进浏览器，再上传或解析（`sysdlg/select/pickFiles.ts`、`opendan/web/src/pickFile.ts`）。

安装对话框的产品定义已经有了：[App Service PRD](../product/app_service/BuckyOS_App_Service_PRD.md)、[Sys Dlg](<../product/BuckyOS Sys Dlg.md>) 的 `sysdlg/app_installer` 一节、[UI DataModel](../src/frame/desktop/src/app/app-service/UI_DATAMODEL.md)。PRD §10 列了 10 项后端集成缺口，本单的 I 组与它对应，不另写一套。

### 2.7 reader 与 writer

| 位置 | 用途 | 情况 |
| --- | --- | --- |
| websdk `cli/modules/pikg_protocol.ts`、`pikg_archive.ts` | CLI 的 build、pack、info，`skill install` | 校验最全。`inspectPikg` 接收文件路径、依赖 Deno / Node 宿主，没有从包入口导出，浏览器用不了 |
| `buckyos-api/src/pikg.rs` 的 `PikgReader` | Installer、staging、ext_tools | 全量校验；不认 `agent_skills` |
| aiworkspace `store/src/library.rs` 的 `read_pikg` | `ext.install` | 只取 AppDoc 的形式和 `aiws` payload |
| OpenDAN WebUI `src/pikg.ts` | Skills 页 | 手写 zip 和 tar；不算对象 ID，不看 AppDoc schema，不支持 zip64 |
| lib_opendan `skills.rs` 的 `read_pikg` | 只有测试在用 | — |

writer 三份：websdk CLI 的 `pikg pack`；Rust 的 `PikgBuilder`（`app.publish` 和 Agent runtime 包）；Python 的 `pack_aiws`（`src/tools/finish_agent_tools_copy.py`，打画报包）。

TypeScript 和 Rust 两份校验规则已有不一致，例如构建机路径只有 TypeScript 查【转述】。

### 2.8 文档与代码不一致的地方

- `format.md` 把 Rust reader 链到 `src/frame/control_panel/src/pikg.rs`，文件已经移到 `src/kernel/buckyos-api/src/pikg.rs`。
- `format.md` §5 和 websdk `doc/modules/pikg.md` 把 `aiws` 写成“控件包”，清单示例是 `workspace_templates: []`，没有写包可以带模板。
- 安装协议 §2.2 的类型约束没有 `aiws`，也没有说明 `agent_skills`；§2.1 的 JSON Schema 里 `app_type` 的枚举只有 `service`、`dapp`、`web`、`agent`。
- 生命周期文档 §5 的标题是“三种包的消费入口”，实际是六种。
- App Service PRD 写“不扩展……卸载”，后端和 CLI 已经有卸载。
- websdk `pikg.md` 没有列 `pikg init --composite`。

### 2.9 与 v0.4 的差距

| v0.4 | 现状 |
| --- | --- |
| 七阶段流水线、阶段隔离、可恢复 | 已实现，且更严格 |
| 七种就绪状态 | 已实现，枚举一一对应 |
| 先下载再安装 | 已实现；下载在客户端做 |
| 容器含 `objects/`、`chunks/`、`assets/`，按 chunk 寻址 | 没有 `chunks/` 和 `assets/` |
| 部分包、引导包 | Rust reader 支持，CLI 只产完整自包含包 |
| Load 与 Import 分离 | 没有，Prepare 一律写入 named store |
| 已签 AppDoc、包级签名、Packager | 都没有 |
| 多档信任策略 | 实际生效的只有 `NORMAL` 和 `LOCAL_DEVELOPER`，外加内部的 `SYSTEM_INTERNAL` |
| 标准三步 UI、`.pikg` 文件关联、网页唤起 | UI 是 mock；没有文件关联；网页唤起有路由和 jump 动作，但真实模式下走不通 |
| 分享、应用商店、Curator、Referrer | `referrer` 收了不用，其余没有 |
| 经济模型、安装成功证明 | 没有，`proof_id` 恒为空 |
| Activate 含健康检查，成功前保留回滚 | 没有 |
| 多 Node 一致性（当时的待定项） | 仍未解决 |
| App 变体含 Hybrid | 被类型约束禁止；新增了三种非 App 类型 |

最大的差距是结构上的。v0.4 里 pikg 是 App 的交付载体，Installer 是唯一的消费者。现在它是通用的扩展容器，“类型对应到哪里落地”这一层没有成文，每加一种类型就各自重做校验、确认、记录和卸载。§2.5 的问题多数出在这些重做的部分。

## 3. 冻结内容

### 3.1 冻结前要收掉的七处不一致

| # | 不一致 | 处理 |
| --- | --- | --- |
| 1 | 协议定义的签名是 detached envelope，reader 认的是 `APPDOC.jwt`，owner 清单写的是 meta.jwt；都没有生产者 | Q1 |
| 2 | `agent_skills` 只在 TypeScript 是类型 | Q2 |
| 3 | `aiws` 的文档只写控件，实际还有模板 | F2、F5，照代码改文档 |
| 4 | 包身份：aiws 用 AppId，ext_tools 用清单的 `id`，skill 用客户端给的包名 | §3.4，XE2、XS2 |
| 5 | 同版本与降级：Repo 和 aiws 库拒绝同版本的新内容，skill 直接覆盖，aiws 库允许降级，App 拒绝降级 | §3.5 规则 4 |
| 6 | 子包内容的形式：owner 清单是对象闭包（dir object 加全部 named object），实现是整个 `tar.gz` | Q11 |
| 7 | 建立在某种类型之上的标准（花园、画报）没有声明的位置，靠 App 名和模板的 `meta` 约定 | Q13、N1、N2 |

### 3.2 容器 v1

除 Q11 以外冻结为现状，改动有五处：

- **签名 entry** 按 Q1 的答复定。
- **子包内容的形式**按 Q11 的答复定。
- **不认识的 entry** 的处理写进规范。建议是忽略：以后加 entry 不必升容器版本。现状先由 T0-1 确认。
- **`objects/` 附加对象**的用途写进规范：除了 AppDoc 引用的对象，还可以随包带收录证明、发售条款、购买凭证这类不属于包正文的对象（§3.11、§3.12）。它们不进 AppDoc 的对象 ID，这一版安装器不验证、不使用，也不拒绝。现状先由 T0-13 确认。
- **MIME 类型**定为 `application/vnd.buckyos.pikg+zip`，登记到 websdk 的 `content_mime.ts`（§8 第 2 条）。判断一个文件是不是包仍然看内容，不看扩展名。

格式本身不设整包和 payload 的大小上限，上限按类型写进登记表（§3.10）。

公开格式只有完整的自包含包。Rust reader 对缺 payload 的包的支持留作内部能力，不写进公开规范（先由 T0-2 确认没有生产者）。

### 3.3 类型登记表

登记表分两层。上层按 owner 清单的领域列出“有哪些种类的包”，下层按 `app_type` 列出“这种形式的包怎么落地”。一种包在上层有一行，并指向下层的一行。

**上层：领域与种类**

| 领域 | 种类 | 落地形式（`app_type`） | 建立在类型之上的标准 | 状态 |
| --- | --- | --- | --- | --- |
| dapp | web-app | `web` | — | 有 |
| dapp | app service | `dapp` | — | 有 |
| agent | agent 模板 | `agent` | — | 有 |
| agent | skills | `agent_skills` | — | 有 |
| agent | 秘密花园 | `web` | 子类 `garden`：`web/garden.json`、读取接口 `/home/<user>/garden/<AppInstanceId>/…` | 有，靠名字约定（N1） |
| agent | 画报模板 | `aiws` | 模板分类 `paper`：角色块和 `meta` 的约定 | 有，靠 `meta` 约定（N2、N3） |
| agent（Q15） | 扩展工具 | `ext_tools` | — | 有 |
| aiws | 控件（三种 kind） | `aiws` | — | 有 |
| aiws | 模板 | `aiws` | 分类：工作区、画布，以及 `paper` 这样的标准分类 | 有，没有分类字段（N2） |
| aiws | 数据源 | `aiws` | — | 没有（N4、Q14） |
| aiws | 素材包 | `aiws` | — | 没有（N5、Q14） |
| 工作流 | 工作流 | 新类型 | — | 下版本（N6） |

花园和画报说明了一件事：领域和落地形式是两回事。花园属于 agent 领域，落地形式是 web 应用；画报模板属于 agent 领域，落地形式是 aiws 模板。所以登记表要有“建立在类型之上的标准”这一列，并定下标准写在哪里、包怎么声明自己符合它（Q13）。

**下层：落地形式**

冻结后的样子。“谁能装”一列是 Q3 选项 (b) 的结果，答复不同就跟着改。每种形式的大小上限见 §3.10。

| 类型 | payload 清单 | 作用域 | 落地方 | 谁能装 | 升级 | 卸载 |
| --- | --- | --- | --- | --- | --- | --- |
| `web` | 无 | 用户 | control_panel + Scheduler + node_daemon | 用户本人 | 版本更高，确认页显示旧到新 | `apps.uninstall`，数据按 data_policy 处置 |
| `dapp` | 无 | 用户 | 同上 | 管理员确认（Lite 上用户可装自己的 Deno 脚本应用，维持） | 同上 | 同上 |
| `agent` | Agent 包（`agent.toml` 等） | 用户的模板库 | control_panel `agent_mgr` | 管理员确认 | 重新登记；自动更新的 Agent 跟随 | 新增（XA3）；仍被 Agent 使用时拒绝 |
| `agent_skills` | `SKILL.md` 的 front matter | 单个 Agent | 该 Agent 的服务（opendan） | Agent 的 owner | 同 AppId 版本更高；计划列出新增、替换、移除 | `skills.remove`；被替换的内置 skill 当场恢复（XS4） |
| `aiws` | `aiws-manifest.json`、`component.json`、模板快照 | 用户的库 | aiworkspace | 用户本人 | 版本更高（XW1）；工作区里的定义另由 `ext.upgrade` 升 | `ext.uninstall`；已引入工作区的定义不受影响 |
| `ext_tools` | `ext-manifest.json`（`buckyos.ext_tools/1`） | Zone，每个节点 | Repo + Scheduler + node_daemon | 管理员 | 管理员把期望版本改高，同一 AppId 内 | 停用即从节点移除；Repo 里的包保留 |

`service` 不是包类型：它没有 `.pikg`，只保留在 AppDoc 的 `app_type` 取值里。

### 3.4 包身份与版本

- **身份是 AppId**（AppDID 的可逆形式）。展示名、ext_tools 清单的 `id`、skill 的包名都只是显示和命令行里的简写，落地方的记录和“是不是同一个包”的判断用 AppId。
- **版本**是 AppDoc 的 `version`，按语义版本比较。
- **内容身份**是 `appdoc:` 对象 ID；**文件身份**是 `pikg_digest`。只重新封装 ZIP 会改变后者而不改变前者，落地方判断“内容变没变”用前者。

### 3.5 六条共同规则

每个落地方都满足，RPC 可以不同名。

1. **检查不改状态。** 返回同一种摘要：包身份、版本、类型、落到哪里、会替换什么、风险项、阻塞原因，以及一个覆盖内容身份、目标和参数的指纹。
2. **提交绑定检查。** 提交时带上检查返回的指纹，服务端重算，不一致就拒绝。
3. **记录同样的最小字段**：AppId、版本、`app_doc_object_id`、`pikg_digest`、可信度、确认人、时间，以及来源：谁转给我的、从哪个收录源来的，没有就留空（§3.11）。
4. **版本规则一致**：
   - 同 AppId 同版本、内容相同，返回已满足。
   - 同 AppId 同版本、内容不同，拒绝，要求换版本号。
   - 版本更高是升级，确认页显示旧版本到新版本。
   - 版本更低默认拒绝（例外见 Q6）。
   - 不同 AppId 撞了同一个短名（skill 名、ext_tools 的 `id`、命令名），必须显式确认替换，不能静默覆盖。
5. **每种类型都能卸载**，登记表写明删什么、留什么。
6. **可信度如实标注**，三档：`builtin`（随系统或预装）、`verified`（resolver 有权威证据）、`unverified`（其余）。界面对 `unverified` 的包显示“未验证的发布者”，包里自称的发布者名字不当作可信信息展示。

现状对照：

| 规则 | App 类 | agent 模板 | agent_skills | aiws | ext_tools |
| --- | --- | --- | --- | --- | --- |
| 1 检查 | `apps.inspect` | 同左 | `skills.install_plan` | 没有单独的检查 | `ext_tools.plan` 只覆盖启用，不覆盖导入 |
| 2 绑定 | 有 | 没有 | `plan_digest` | 没有 | 没有 |
| 3 记录 | 有，确认人写错 | 缺确认人 | 包名、版本、digest；没有 AppId 和对象 ID | 没有 AppDoc 对象 ID | 没有发布者 |
| 4 版本 | 降级拒绝 | 没查 | 不比较 | 不比高低 | 管理员指定版本 |
| 5 卸载 | 有 | 没有 | 有 | 有 RPC，没有界面 | 停用 |
| 6 可信度 | 有证据快照，界面没接 | 同左 | 没有 | `mode` 一列 | 没有 |

### 3.6 入口：打开一个 `.pikg`

所有入口进同一个对话框（`sysdlg/app_installer`）：

- 文件管理器里双击或“打开方式”。安装作为内建的处理器登记，和内建 Preview 同一种做法。
- 对话框和 App Service 安装页里的“选择应用包”，用系统选择器。
- MessageHub 里收到的 `.pikg` 附件。
- 分享对话框对 `.pikg` 的提示，改成带着文件打开对话框。
- `/sysdlg/app_installer?identifier=…` 链接和 jump 动作（已有）。
- 各落地方页面里的入口（Add Agent 向导的“安装其它模板”、设置里的扩展工具、AIWS 的“导入 .pikg”），拉起同一个对话框。Skills 页是嵌入的 Web App，保留它自己的计划对话框，但共用 reader、来源通道和六条规则。

对话框先检查，再按类型进各自的确认页：

| 类型 | 确认页显示 | 提交 | 完成后 |
| --- | --- | --- | --- |
| `web`、`dapp` | 现有的检查页和计划页：目标、组件、服务、权限、数据、环境变量、高风险参数、自动启动 | `apps.submit` | 任务页，“打开应用” |
| `agent` 模板 | 模板名、版本、带的 skill、权限、runtime 要求、高风险参数；更新时列出会跟着更新的 Agent | `apps.submit`（模板登记） | “用它创建 Agent” |
| `agent_skills` | 先选 Agent（只列自己的）；然后是 Skills 页现有计划对话框的内容：每个 skill、替换提示、缺的命令、风险 | 该 Agent 的 `skills.install_plan`、`skills.install` | “打开 Skills 页” |
| `aiws` | 包里的控件（kind）和模板；含 `html` 控件时的提示；库里已有的版本到新版本 | `apps.submit`（转 `ext.install`） | “打开 AI 工作区”“用模板新建” |
| `ext_tools` | 管理员才能继续；提供的命令、平台、大小、依赖与冲突、在线项；第二步选是否启用 | `ext_tools.import`，然后 `ext_tools.plan`、`ext_tools.set_desired` | “打开扩展工具” |

### 3.7 谁能装什么

这是 S 组的前提，选项在 Q3。推荐的 (b) 按“包能不能在节点上执行代码”分两档：

- `web`（静态）、`aiws`、`agent_skills`：用户给自己装。
- `dapp`、`agent` 模板、`ext_tools`：Zone 管理员确认。界面用已有的 sudo 密码框，后端在 `apps.submit`、`apps.install.confirm`、`apps.install.retry` 校验（PRD §10 已列为待补）。

### 3.8 这一轮不实现的

公开的部分包、Load / Import 分离、包级签名与 Packager、分享、应用商店、安装证明、分成与支付、Hybrid 应用。它们没有被否定。收录和付费以后挂在哪里已经在 §3.11、§3.12 定了位置，其余的以后按 Q7 定的兼容规则加。

### 3.9 新增类型的门槛

新类型要同时给出：子包键、payload 清单及其版本号、登记表上下两层各一行、六条规则各自怎么满足、大小上限、reader 两端的类型约束、F6 里的一个样例包和拒绝向量。缺一样就不算支持这种类型。下个版本的工作流类型按这个门槛立项。

在已有类型之上加一种标准（像花园、画报）不算新类型：登记表上层加一行，写明标准文档在哪里、包怎么声明。

### 3.10 大小限制（owner 的问题一）

有，但都不在格式里：

| 层 | 现在的限制 | 落点 |
| --- | --- | --- |
| 容器 | 整包和 payload 没有上限（ZIP64）；entry 最多 4096 个；AppDoc 1 MiB；其他 metadata 单个 8 MiB、合计 64 MiB | `buckyos-api/src/pikg.rs`、`format.md` |
| 传输 | 单块 32 MiB，分块传，不限总量 | 安装协议 §2.4 |
| 前门的 staging（App、Agent 模板、经前门装的 aiws 包、扩展工具包） | 每个主体 1 GiB，每个 Zone 2 GiB。单个包因此不能超过 1 GiB | `app_staging.rs:31-32` |
| aiws | 整包 256 MiB，payload 256 MiB，最多 4096 个文件；CLI 的 `--install` 上传不超过 32 MiB；模板的 `meta` 4 KiB | `aiworkspace/store/src/library.rs`、`server/src/ext.rs:145` |
| agent_skills | 服务端的 kRPC 请求体 1 MiB，折合文本大约 750 KiB；客户端放行 payload 64 MiB、整包 128 MiB | §2.5 |
| ext_tools | staging 的 1 GiB。更大的东西（Chromium、字体）做成“在线项”，由节点自己从上游下载 | — |

问题有三个：上限散在各处没有成文；skill 包的服务端上限和客户端差了两个数量级；1 GiB 对带镜像的 app service 偏小。

冻结时定的规则：

- 格式不设整包上限。
- 每种落地形式的上限写进登记表，由落地方执行，在检查阶段就报超限，不等到提交。
- 取值：metadata 的限制维持；staging 配额改成设置项，默认值按 T0-9（I8）；aiws 维持 256 MiB；skill 包改成传引用以后（XS1）定为 64 MiB，和客户端一致。

Q11 如果选对象闭包形式，entry 数 4096 的上限要一起重定：一个文件一个对象的话，稍大的应用就会超过。

### 3.11 收录人的利益（owner 的问题二）

**v0.4 的设计**：Curator 是应用的收录源或收录人，给 App 签发收录证明（Inclusion Proof，含分类、评分、审查信息）；AppDoc 里有 `curators` 列表；安装成功证明的 `details` 记下 referrer、curator、source；分成写在 AppDoc 的 `economics.revenue_split` 里（author、source、referrer 三方）。

**现状**：没有实现，只有两个空壳。

- cyfs-ndn 里有收录证明这种对象（`InclusionProof`，类型 `cyinc`：被收录内容的对象 ID、收录人、评分、收录到哪个集合、审查链接）。没有任何安装相关的代码读写它。
- AppDoc 从 `BaseContentObject` 继承了 `directory` 字段，值的类型 `Curator` 是一个空结构。
- 标识符来源的 `referrer` 参数收了不用；本地包来源没有这个参数；安装记录的 `proof_id` 恒为空。

**对冻结的影响**：容器不用改。收录关系不属于包的正文：AppDoc 由 owner 签，收录证明由收录人另外签发，指向内容的对象 ID，两者互不包含。这一版只定三件小事，都不涉及分成：

1. 规范写明 `objects/` 可以带收录证明（§3.2）。朋友转发一个从某个收录源拿到的包时，证明跟着包走。
2. 每条安装记录记下来源（规则 3）。以后做安装证明和分成时，历史上的安装有据可查。本地包来源补一个可选的来源说明；[Sys Dlg](<../product/BuckyOS Sys Dlg.md>) 的公开参数里已经有 `ref`，语义是“不提高信任等级”。
3. AppDoc 的 `directory` 字段写明含义，或者标成保留。

分成取决于付费，见下一节。

### 3.12 付费的逻辑（owner 的问题三）

**v0.4 的设计**：价格和分成写在 AppDoc 的 `economics` 里；购买凭证是独立的对象（买的是某个版本或版本范围）；支付方式有传统支付、USDB 合约自动分账、HTTP 402、离线授权；先锁定资金，内容取得并验证后再放款。

**现状**：没有实现。

- AppDoc v1 没有 `economics`，只有 `presentation.license` 一个字符串。
- 没有购买凭证，也没有任何授权检查。
- App Service PRD 写明它不承担购买，购买归 Library。

**对冻结的影响**：只有一件事要现在定，就是价格和分成的声明以后放在哪里。AppDoc 的根对象拒绝不认识的字段，冻结以后再往里加字段，旧的 reader 就读不了新的包。三个选项（Q12）：

- (a) 不放进 AppDoc。另立一个由 owner 签名的“发售条款”对象，指向 AppDID 和版本范围，写价格和分成；购买凭证也是独立对象。两者都可以作为 `objects/` 附加对象随包走。
- (b) 现在就在 AppDoc v1 里加一个可选的 `economics`，这一版只校验形状。
- (c) 现在不定，以后升 AppDoc v2。

建议 (a)，两个理由：

- 价格会变。放在 AppDoc 里，改一次价就改了 AppDoc 的对象 ID，而同一个版本的内容身份不应该变（规则 4）。
- v0.4 对离线授权的说法本来就是“放进独立的授权区，不改变内容的 Object ID”，容器的 `objects/` 已经能带这样的对象。

选 (a) 的话，冻结的格式不需要为付费改任何东西。

## 4. 任务

每项写：做什么，落点，依赖。

### 4.1 T0 核对（先做，结果可能改动 §3）

| 编号 | 核对什么 |
| --- | --- |
| T0-1 | Rust 和 TypeScript 两份 reader 遇到不认识的 ZIP entry 是拒绝还是忽略。 |
| T0-2 | 现有的包（rootfs 预装、`ext-core`、`ext-fonts`、`paper`、测试样例）有没有带 `APPDOC.jwt` 的，有没有缺 payload 的。 |
| T0-3 | 多节点下，Repo 里的 ext_tools 包内容怎么到别的节点的 named store。 |
| T0-4 | `apps.inspect` 的真实返回和安装对话框计划页用的 mock 形状，逐字段对照。U0 的输入。 |
| T0-5 | `apps.inspect` 现在对 `agent` 模板、`aiws`、`ext_tools` 的包返回什么，能不能直接当确认页的摘要。 |
| T0-6 | `LOCAL_DEVELOPER` 下有没有把调用者和包的 owner 绑定的检查。我只看到“包里自称的 owner”和“DID 名字推出的 owner”的比对（`app_install_resolver.rs:230-277`）。 |
| T0-7 | 网关是否放行第三方 App 调 `/kapi/<agent_id>` 的 `skills.*`。 |
| T0-8 | named store 里的 staging 对象是否已经按内容寻址校验，即每次打开整包重算 SHA-256 能不能省。 |
| T0-9 | 典型 docker 应用包有多大，用来定 staging 配额的默认值。 |
| T0-10 | TypeScript 和 Rust 两份 reader 的校验差异清单。R5 的输入。 |
| T0-11 | `app fetch --plan` 对 aiws 包、Agent 模板包端到端能不能走通。 |
| T0-12 | app service 升级时节点上的实际顺序：什么时候停旧的、什么时候起新的、新的起不来时停在什么状态。I11 的输入。 |
| T0-13 | `objects/` 附加对象：两份 reader 各接受哪些对象类型，不被 AppDoc 引用的对象是忽略还是拒绝，有没有生产者。 |
| T0-14 | 换成对象闭包形式要动哪些地方（Q11 的输入）：CLI 的 pack、两份 reader、Prepare 的导入、node_daemon 解包；各类现有包大约有多少个文件。 |

### 4.2 F：冻结文档（等 Q1、Q2、Q3、Q7、Q11、Q12、Q13）

| 编号 | 做什么 |
| --- | --- |
| F1 | `doc/pikg/format.md` 改成 v1 规范：开头写冻结声明（版本、日期、兼容规则），补子包内容的形式（Q11）、不认识的 entry、签名 entry、`objects/` 附加对象的用途、MIME 类型，修正 Rust reader 的链接。 |
| F2 | 新增 `doc/pikg/types.md`：两层类型登记表（§3.3）、身份与版本（§3.4）、六条规则（§3.5）、新增类型的门槛（§3.9）、各类型的大小上限（§3.10）、收录与付费的挂接位置（§3.11、§3.12）。这是这些内容唯一的维护位置。 |
| F3 | `doc/pikg/README.md` 的权威表加 F2 一行；`aiws` 一行改成“控件与模板包”。 |
| F4 | 安装协议 §2.2 补 `aiws`、`agent_skills` 并指向 F2；生命周期文档 §5 改成全部类型。 |
| F5 | websdk `doc/modules/pikg.md`：`aiws` 一节写上模板，补 `init --composite`。 |
| F6 | 共用的样例与拒绝向量：每种类型一个最小样例包，加一组应当被拒绝的包，TypeScript 和 Rust 的测试读同一份。现在只有 AppDoc 有 golden。 |

### 4.3 S：权限模型的缺口（等 Q3；S3 等 Q8，S6 等 Q9）

| 编号 | 规则 | 做法 |
| --- | --- | --- |
| S1 | 往 Zone 的 Repo 写包是管理员操作；输入是已经进 staging 的包，不是服务端路径 | `app.publish` 加管理员检查，入参改成和 `ext_tools.import` 一样的 staging handle；CLI 的 `app publish` 改成本地 `pikg pack` 后上传。连带 XE2 |
| S2 | 包里的 `container_param`、`start_param` 不能在没有管理员看到的情况下生效 | Q3 选 (b) 或 (c)：计划摘要单列这两项（I10），Agent 模板登记走确认（XA1）。Q3 选 (a)：非管理员提交的包带这两项时拒绝 |
| S3 | 按模板加进工作区的 HTML 控件，只有调用者能管理这个工作区时才是 `trusted` | `ext.add_from_template` 的提交按调用者的权限判 `trusted`，不再因为 internal 加 import 一律给。`ext.create_from_template` 的调用者是新工作区的所有者，不受影响 |
| S4 | 先确认，后分流 | I1 |
| S5 | `LOCAL_DEVELOPER` 不是绕过“谁能装”的办法 | 策略仍可自选，但装什么要不要管理员由类型决定（§3.7），不由策略决定 |
| S6 | skill 只有 owner 能装 | 按 Q9 的答复 |

### 4.4 R：reader 归一

| 编号 | 做什么 | 落点 |
| --- | --- | --- |
| R1 | 把 PIKG 的读取与校验拆成不依赖 CLI 宿主的模块，输入是字节或可随机读取的 Blob，从 `buckyos` 包的浏览器入口导出；CLI 继续用它 | websdk `cli/modules/pikg_protocol.ts`、`pikg_archive.ts`、`src/browser.ts` |
| R2 | OpenDAN WebUI 的 `src/pikg.ts` 换成 R1；Desktop 需要在浏览器里读包时也用它 | `src/frame/opendan/web` |
| R3 | Rust：`AppType` 加 `AgentSkills`（Q2）；aiworkspace 的 `read_pikg` 改用 `PikgReader`，只保留 bundle 校验；删掉 lib_opendan 里只有测试在用的 `read_pikg` | `buckyos-api`、aiworkspace、lib_opendan |
| R4 | `pack_aiws`（Python）改成调 `buckyos pikg pack`；做不到就把它的产物纳入 F6 | `src/tools/finish_agent_tools_copy.py` |
| R5 | 按 T0-10 的差异清单对齐两份 reader，用 F6 的向量守住 | websdk、`buckyos-api` |

### 4.5 I：前门与 App 类安装

| 编号 | 做什么 | 依赖 |
| --- | --- | --- |
| I1 | 类型分流挪到核对 `approved_plan_fingerprint` 之后，Agent 模板和 aiws 两条路都绑定确认 | — |
| I2 | 客户端给的目标与节点清单核对，OS 和架构取节点信息；缺省目标的规则写明 | — |
| I3 | `approved_by` 记确认人 | — |
| I4 | 按 Q3 的答复，在 `apps.submit`、`apps.install.confirm`、`apps.install.retry` 校验管理员的 sudo | Q3 |
| I5 | `apps.install.status` 补齐恢复用的快照：计划和 AppDoc 的展示快照、commit point、`retry_of`、按提交边界算出的 `available_actions`（PRD §10） | T0-4 |
| I6 | 状态里分开“配置已发布”“已部署”“运行正常”，按 `DeploymentIdentity` 聚合节点上报（PRD §9、§10） | — |
| I7 | Zone 里的包直接进 staging：`apps.staging.finalize` 接受 Zone 路径，服务端读，不经浏览器 | nfs_server 的路径对象 ID（[nfs-server-file-objid-todo](nfs-server-file-objid-todo.md)） |
| I8 | staging 配额改成设置项，默认值按 T0-9；同一个 handle 不重复整包哈希（按 T0-8） | T0-8、T0-9 |
| I9 | 升级后的回退，按 Q6 的答复 | Q6 |
| I10 | 计划摘要里单列高风险参数；CLI 的确认摘要也打印 | — |
| I11 | app service 的升级（owner 清单）：确认页显示旧版本到新版本和“服务会中断”；新版本起不来时的状态如实显示（I6），能不能回退按 Q6；数据目录跨版本不变是现状，写进登记表 | T0-12、Q6 |
| I12 | 安装记录记下来源（规则 3、§3.11）；本地包来源接受可选的来源说明 | — |

### 4.6 X：各落地方

**XE：ext_tools**

| 编号 | 做什么 |
| --- | --- |
| XE1 | `ext_tools.import` 核对 `platforms` 与子包键，和 `app.publish` 用同一个函数。 |
| XE2 | 目录和期望状态按 AppId 记；升级只在同一个 AppId 内选版本；不同 AppId 的同名包在导入时提示冲突。 |
| XE3 | 期望记录解析失败时保持已安装的包不动，在状态里报错；control_panel 的 `status` 不因一条坏记录整体失败。 |
| XE4 | 只有种子的包进目录视图，标明来自种子；计划能解释“不在 Repo”。 |
| XE5 | payload 相同而 `pikg_digest` 不同时不重装。 |
| XE6 | 多节点的内容分发，按 T0-3 的结果定。 |

**XS：agent_skills**

| 编号 | 做什么 |
| --- | --- |
| XS1 | `skills.install_plan`、`skills.install` 接受包的引用（staging handle 或对象 ID），由 Agent 的服务自己读包和校验（R3 的 reader）。客户端解包传文件的做法只留给草稿和目录来源。这同时解决 1 MiB 上限和浏览器里的手写解析。 |
| XS2 | 记录里存 AppId、版本、`app_doc_object_id`、`pikg_digest`；版本规则按 §3.5 规则 4。 |
| XS3 | 升级时移除新版本不再包含的 skill，并在计划里列出。 |
| XS4 | 删除替换过内置 skill 的包时，当场从 Agent 包恢复内置的那份，钉住模板版本时也恢复。 |
| XS5 | Skills 页的计划带上页面当前选的 runtime。 |

**XA：agent 模板**

| 编号 | 做什么 |
| --- | --- |
| XA1 | 登记走确认（I1），确认页的内容见 §3.6。 |
| XA2 | 核对创建 Agent 的内部安装只用登记时那份 AppDoc（对象 ID 相同）。 |
| XA3 | 模板删除：新增 RPC、CLI 和界面；仍被 Agent 使用时拒绝。 |
| XA4 | 模板更新的同步删除模板里去掉的文件，只删来源是模板包的。 |
| XA5 | `buckyos pikg init` 支持 Agent 模板。 |
| XA6 | 模板升级（owner 清单）：钉住版本的 Agent 可以手动“更新到新模板”；更新前给出变更摘要，分四类：新增、更新、因为 Agent 自己改过而保留、删除。“Agent 自己改过的不覆盖”是现状（`opendan/src/rootfs.rs` 按上次安装时的哈希判断），保持。 |

**XW：aiws**

| 编号 | 做什么 |
| --- | --- |
| XW1 | 库按语义版本比较，版本规则按 §3.5 规则 4。 |
| XW2 | 记录 AppDoc 的对象 ID。现在同版本只改了标题这类不进摘要的字段，会返回 `satisfied` 而且不更新。 |
| XW3 | 读包时加真实的上限，或者随 R3 换成 `PikgReader`。 |
| XW4 | S3。 |
| XW5 | `buckyos app install x.pikg` 对 aiws 包不再要求先 `app fetch --plan`。 |
| XW6 | `dev` 模式写进登记表：开发态入口，记录的可信度是 `unverified`。 |

### 4.7 U：界面

| 编号 | 做什么 | 依赖 |
| --- | --- | --- |
| U0 | 把 `AppServiceMockStore` 背后的操作抽成一个 store 接口，加真实实现；mock 实现留给 e2e。对话框和页面的结构不改 | T0-4 |
| U1 | 安装对话框接真：检查、改配置（`apps.plan.recompute`）、确认、提交、任务（`status`、`cancel`、`retry`、`confirm`）；目标节点用真实节点清单 | U0、I5 |
| U2 | 来源改用系统选择器，去掉写死的 Personal Server 列表 | I7（没有它时先按现在的中转方式） |
| U3 | `.pikg` 的打开方式：文件类型（图标、类型名）、内建处理器、MessageHub 附件、分享对话框带文件 | F1 |
| U4 | 类型分流和四个非 App 确认页（§3.6） | T0-5、R1、R3 |
| U5 | App Service：详情页的启停、升级（`apps.upgrade.check` 后进对话框）、卸载（含数据怎么处置）；首页任务条用真实任务 | U0 |
| U6 | 设置里的扩展工具：导入 `.pikg`；页面自己查管理员 | U4 |
| U7 | Agent 模板：Add Agent 向导的“安装其它模板”改成按钮；模板列表显示来源、版本、被哪些 Agent 使用，可更新、可删除 | XA3、U4 |
| U8 | AIWS：库的卸载和版本；“导入 .pikg”改走对话框 | U4 |
| U9 | Skills 页：换 R1 的 reader；大包不经浏览器（XS1） | R1、XS1 |
| U10 | 手机：对话框各步在 375px 下的布局、返回键；iOS Safari 和 Android Chrome 实机 | U1、U4 |
| U11 | BuckyOSApp：`.pikg` 的文件关联，打开后存进 Zone 并拉起对话框 | Q10 |

新增文案按 Desktop 现有的语言集补齐。

### 4.8 D：文档、手册、测试

| 编号 | 做什么 |
| --- | --- |
| D1 | 按 [AGENTS.md](../AGENTS.md) 的联动表检查手册：`buckyos_app_dev`、`buckyos_dev_release`（PIKG 与 Installer）、`opendan_agent_dev`、`skill_authoring`、`ui_core`（skill 安装）、`aiworkspace_template_dev`（aiws 包）、`buckyos_admin`（ext-tools）。 |
| D2 | App Service PRD、Sys Dlg 的安装对话框一节、UI DataModel：从“Mock 原型”改成真实集成后的状态，加上类型分流。 |
| D3 | `test/app_installer_test/pikg_samples/` 补齐每种类型的样例（与 F6 共用）。 |
| D4 | Desktop 的 mock e2e 保留；新增真实 Zone 的验收用例（§6）。 |

### 4.9 N：owner 清单里现在没有的

| 编号 | 做什么 | 依赖 |
| --- | --- | --- |
| N1 | 子类的声明（花园）：按 Q13 的答复给花园一个声明位置。建议用 AppDoc 的 `categories`，写成 `["web", "garden"]`；`garden-template` 的 `app.json` 跟着改；Agent 浏览器的花园列表和 `site garden` 按子类找应用，不再靠 App 名的前缀。登记表上层写明标准文档在哪里（`garden-template/README.md`、Personal Site Protocol） | Q13 |
| N2 | aiws 模板分类：清单的模板条目加 `category`，清单版本加一。取值是 `workspace`（整个工作区，带权限设计，只用于新建）、`canvas`（画布，用于加进已有工作区），以及登记过的标准分类（`paper`）。`ext.list_library` 带出分类；Desktop 的“按模板新建”按分类分组。模板带权限设计这件事（`permissions.json`）补进 README 的模板一节 | Q13 |
| N3 | 画报模板的标准成文：角色块、`meta` 的字段、填法，现在分散在 `aiws-packages/paper/make.ts` 和手册 `topic_desk/references/paper.md` 里。写成一份标准，别人做的画报模板按它声明 `category: paper` | N2 |
| N4 | 数据源包：先出定义，实现按 Q14。要回答：包里带什么（表结构 `schema_id`、Source 定义、同步程序）；落到哪里（表和 Source 定义进工作区，同步程序是 Agent 的 `sync.*` 任务）；谁能装。同步程序在 Agent 的宿主上执行，带同步程序的数据源包不属于 §3.7 里“只影响安装者自己数据”的那一档 | Q14 |
| N5 | 素材包：先出定义，实现按 Q14。要回答：素材指什么（图片、图标、形状、背景、音频）；在库里怎么浏览；插进画布时是引用库里的对象还是复制一份；和字体包（`ext-fonts`，走扩展工具）的分界 | Q14 |
| N6 | 工作流类型：下个版本，按 §3.9 的门槛立项，本单不做 | — |

数据源包和素材包以后都是往 aiws 清单里加新的内容列表。清单“只增不改”（§0 第 2 条），所以它们晚于冻结不会破坏冻结。

## 5. 实施顺序

**第 0 步，不等答复：**

- T0 全部。
- R1。
- U0 的接口和真实实现里只读的部分。
- XE1、XE3、XE5、XW3、I2、I3、I10。
- F5，以及 F1 里的链接修正。

**第 1 步，等 Q1、Q2、Q3、Q7、Q11、Q12、Q13：** F 组，出冻结文档。Q11 如果选对象闭包形式，先做 T0-14，再排这一步和后面各步的时间。

**第 2 步：** S 组和 I1（改的是同一处）。

**第 3 步，可以并行的包：**

| 包 | 内容 |
| --- | --- |
| A | Installer 后端：I4 到 I9 |
| B | 安装对话框与 App Service：U1、U2、U5 |
| C | 打开方式与类型分流：U3、U4，R2、R3 |
| D | skill：XS 组、U9 |
| E | ext_tools：XE 组、U6 |
| F | Agent 模板：XA 组、U7 |
| G | aiws：XW 组、U8 |
| H | 子类与模板分类：N1、N2、N3；N4、N5 的定义稿 |

B 依赖 A 的 I5；C 依赖 R1；A 里的 I11、I12 和 F 包的 XA6 来自 owner 清单。

**第 4 步：** U10、真实 Zone 验收、D 组。U11 按 Q10。

## 6. 验收

| 编号 | 验收什么 |
| --- | --- |
| V1 | 每种类型“一包到底”，在真实 Zone 上：CLI 打包，Desktop 上从 Zone 选包安装，看到落地的证据，升级，卸载。八个包：静态 web、脚本 dapp、docker dapp、Agent 模板（并用它创建 Agent）、skill 包、aiws 控件包、aiws 模板包（`paper`）、ext_tools 包。 |
| V2 | 同样的流程在手机浏览器上走一遍。从 Zone 选包时，包的字节不经过手机（看网络请求）。 |
| V3 | 普通用户和管理员对每种类型的结果符合 Q3 的答复。 |
| V4 | 同版本不同内容被拒；降级被拒；指纹不一致被拒；每种类型的记录里都有规则 3 的字段。 |
| V5 | F6 的样例和拒绝向量在 TypeScript 和 Rust 上结果一致；仓库里搜不到第三份 zip 解析。 |
| V6 | Desktop 上不再有“请用 CLI”这类提示。 |
| V7 | `doc/pikg/` 里提到的每个 RPC、路径、字段在代码里都存在。 |

## 7. 已知风险与不做的事

- **这一版不验发布者签名。** 所有第三方包都是“未验证”，信任来自谁确认了安装。签名闭环做出来以后，可信度从 `unverified` 变成 `verified`，容器按 Q1、Q7 的规则加 entry。
- **服务端不抓 URL**，维持不变。Desktop 上“输入链接”这个来源本单不做，CLI 的客户端下载照旧。
- **多节点**：I2 只核对目标，不解决“包按哪个节点选、Scheduler 把实例放到哪个节点”可能不一致的问题。
- **skill 的 `origin: local`**（Agent 直接写 `cmd_skills/`）是 owner 说过先不管的缺口，本单不动。
- **`references/`、plan skill、goal skill 不冻结进会话**是现状，升级 skill 包会影响进行中的会话。登记表里写明，是否要冻结另议。
- **aiws 的 `html` 控件在同源 iframe 里运行**是既有设计。本单只处理“谁写进去的才算 trusted”（S3）。
- **Q3 选 (a) 时**：S1、S2 不处理的话，“普通用户 / 管理员”的区分在安装这件事上不成立。

## 8. 替 owner 先选的做法

不同意的请直接改。

1. 冻结以代码现状为准，不回到 v0.4；“安装器”包括四条非 App 路径。
2. MIME 类型用 `application/vnd.buckyos.pikg+zip`。
3. 类型登记表放在新文件 `doc/pikg/types.md`。
4. `app.publish` 保留，入参从服务端目录改成 staging handle，限管理员。
5. reader 的归属：TypeScript 在 websdk，Rust 在 `buckyos-api`。
6. payload 清单不冻结，只增不改。
7. 不认识的 ZIP entry 忽略。
8. 降级默认拒绝（PRD 已有）。
9. Skills 页保留自己的计划对话框，不强行并进系统对话框。
10. Desktop 的“输入链接”来源和 Market 页不在本单。
11. 格式不设整包大小上限，上限按类型写进登记表；取值见 §3.10。
12. 登记表分两层：上层按 owner 清单的领域，下层按 `app_type`。
13. 模板分类的取值先定 `workspace`、`canvas`、`paper` 三个。

## 9. 要 owner 定的事

| 编号 | 问题 | 选项 | 建议 |
| --- | --- | --- | --- |
| Q1 | 容器里的签名 entry | (a) 按 owner 清单保留 `APPDOC.jwt`：claims 就是 AppDoc 正文，由 controller 的 key 签；把安装协议 §2.3 从 detached envelope 改成这种形式，golden fixture 重出。这一版 reader 仍然只解码并核对正文一致，验签属于发布闭环。(b) 换成 detached envelope：新 entry `APPDOC.sig.json`，删掉 `APPDOC.jwt`。(c) 这一版不带签名 entry，以后再加 | (a)。清单写的是 meta.jwt；v0.4 的说法也是“签名与编码遵循 DID Document 的约定”；两种形式都没有生产者，改协议文档比改 reader 省事。初稿建议的是 (c)，看到清单后改了 |
| Q2 | `agent_skills` 进不进 Rust 的 `AppType` | (a) 进：`PikgReader` 和 `apps.inspect` 认它，`apps.submit` 对它返回明确的“skill 包要装到某个 Agent 上”。(b) 不进：类型只在浏览器端判断 | (a)。统一入口要求服务端认得全部类型 |
| Q3 | 谁能装什么 | (a) 维持现状，记为已知风险。(b) 分两档（§3.7）。(c) 全部要管理员确认 | (b)。和 PRD 的“管理员授权”、Lite 的准入规则一致 |
| Q4 | 没有签名闭环的这一版，未签名的包在界面上怎么装 | (a) 维持 PRD：用户显式选“本地开发安装”。(b) 策略不变，界面上叫“安装未验证的包”，一步确认，并显示“未验证的发布者”。(c) 等签名闭环 | (b)。装朋友发来的模板包不是“开发”，叫法应该如实 |
| Q5 | 类型分流放在哪里 | (a) 界面分流：对话框按 `apps.inspect` 返回的类型，调各落地方现有的 RPC；后端只补三件事：inspect 认全部类型、已有的两条分流挪到确认之后、各落地方能按引用读包。(b) 后端前门：`apps.submit` 接收全部类型，ext_tools 和 skill 也从它进 | (a)。不改各服务的分工，新增的机制最少 |
| Q6 | 升级后新版本起不来怎么办 | (a) 不做自动回滚；保留最近一个旧版本的包，允许“回到上一个版本”这一种显式降级，确认页写明数据不回退。(b) 不做，只如实显示状态。(c) 自动回滚（v0.4 的设计） | (a) |
| Q7 | 冻结之后的兼容承诺 | (a) 容器 v1 和 AppDoc v1 从冻结日起只做兼容变更；破坏性变更升 `package-meta.v2`，reader 同时支持两版至少一个发布周期；各 payload 清单按自己的版本号，落地方能读它发布过的全部版本。(b) 冻结只是文档层面的，仍然允许 breaking | (a) |
| Q8 | 确认：`ext.add_from_template` 带进来的 HTML 控件，按 11-13 的 Q32 判 `trusted`（S3） | 是 / 否 | 是 |
| Q9 | 装 skill 时，owner 名下其他 App 的 token 算不算 owner | (a) 算（现状，测试写明是有意的）。(b) 只认 owner 自己的登录会话和系统界面，不认第三方 App | 取决于 T0-7：网关放行第三方 App 的话选 (b) |
| Q10 | BuckyOSApp 打开 `.pikg`（U11）放不放进这一轮 | 放 / 后做 | 后做。先把 Desktop 上的入口做通 |
| Q11 | 子包内容的形式，v1 冻结哪一种 | (a) 现状：子包是一整个 `tar.gz`。对象闭包形式记为 v2 的方向，到时按 Q7 的规则两版并存。(b) 按清单改成对象闭包：包是 DirObject 加它引用的全部对象和 chunk。冻结等改完，这一轮的安装器和界面工作顺延 | (a)。对象闭包的好处是升级只传变化的文件、按文件去重、能从 named store 按对象取。代价是 CLI 的 pack、两份 reader、Prepare 的导入、node_daemon 的解包都要改，现有的包全部重打；docker 镜像子包本身是一个大文件，得不到这些好处。选 (b) 之前先做 T0-14 |
| Q12 | 收录和付费以后挂在哪里 | (a) 容器不改：收录证明、发售条款、购买凭证都是独立对象，可以放在 `objects/` 随包走；安装记录记来源；价格和分成不进 AppDoc（§3.11、§3.12）。(b) 现在就在 AppDoc v1 里预留 `economics` 和收录人列表。(c) 这一版完全不管，以后升 AppDoc v2 | (a) |
| Q13 | 建立在类型之上的标准（花园、画报）怎么声明 | (a) 整个包就是一种标准的，用 AppDoc 的 `categories` 从第二项起声明，花园写成 `["web", "garden"]`；aiws 模板的分类写在清单条目的 `category`（N1、N2）。(b) 维持现在的约定：App 名的前缀、模板的 `meta` | (a)。`categories` 是已有字段，cyfs-ndn 里它的注释就是“说明这是什么类型的内容”，不用加新机制 |
| Q14 | 数据源包和素材包放不放进这一轮 | (a) 这一轮只出定义稿（N4、N5），实现放下一轮。(b) 这一轮实现 | (a)。两样现在都没有成形的定义，而清单只增不改，晚做不破坏冻结。数据源包另有一个子问题：带不带同步程序。带的话它要在 Agent 的宿主上执行，安装就不只是往库里放东西 |
| Q15 | 清单里没有 `ext_tools`，它归到哪 | (a) 归在 agent 领域：它是一台机器上所有 Agent 共用的本地工具。(b) 单列一个“系统”领域。(c) 清单是有意不列：这种类型不对外开放，只用于官方包 | (a)。如果是 (c)，登记表里把它标成只接受内置来源，Q3 里它那一档跟着变 |
