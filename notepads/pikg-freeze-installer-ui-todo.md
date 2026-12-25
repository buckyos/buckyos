# PIKG 设计冻结 + 安装器与界面实施 TODO

日期：2026-12-01。状态：**12-02 已实施并提交（buckyos `b304afb1b`、websdk `d8b1426`），收尾的改动见 §11.1；真实 Zone 验收见 §11.7**。Q1–Q16 owner 已全部答复（原话在 §9.1）。答复带出来的 7 件要过目的事在 §9.2，实施中新定的取舍在 §11.5，没做的在 §11.6。

涉及仓库：

- buckyos：`buckyos-api`（`pikg.rs`、`app_doc.rs`、`app_install.rs`、`ext_tools*.rs`）、control_panel（Installer、staging、Agent 模板、ext_tools）、scheduler、node_daemon、aiworkspace、opendan / lib_opendan、Desktop、OpenDAN WebUI、文档与手册。
- buckyos-websdk：`cli/modules`（`pikg*`、`app`、`skill`、`ext_tools`、`aiws`）与 SDK 的导出。
- BuckyOSApp：打开 `.pikg`（U11，owner 定后做，Q10）。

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

owner 12-01 的裁决，一句话一条（原话在 §9.1）：

- 签名用 `APPDOC.jwt`（Q1）；`agent_skills` 进 Rust 的类型（Q2）。
- 这个阶段只有管理员能装包，以后按需要放开（Q3）。
- 按来源显示安全等级：可信签名、朋友的签名、自签、无签名（开发）（Q4）；再加一张“来源 + 类型 + 签名 = 风险等级”的表，有代码的风险高（Q8）。
- 装包只有两个入口：命令行，和系统统一的安装对话框（Q5）。
- 升级不自动回滚，可以显式回到上一个版本（Q6）；冻结后只做兼容变更（Q7）。
- 子包内容 `tar.gz` 和 DirObject 两种并存（Q11）。
- 收录和付费只留记录（Q12）；花园、画报用声明的方式标出来，安装时可以跑检测器（Q13）。
- 数据源包和素材包放下一轮（Q14）；扩展工具算系统扩展，主要是系统集成商在做（Q15）。
- 上架和下架先做“自己的”：作者上架、下架自己的包，Repo 能列出自己上架的全部包（Q16）。

1. **冻结三样东西：容器、类型清单、类型登记表。** 容器（ZIP + AppDoc + `PACKAGE_META` v1 + 子包 payload）和类型清单现状已经稳定，冻结就是把现状写成规范，并收掉 §3.1 的七处不一致。类型登记表（每种类型的作用域、落地方、谁能装、记录、升级、卸载）现在没有成文，各落地方各做各的，是这次要补的。
2. **各类型 payload 里的清单不冻结。** `aiws-manifest.json`、`component.json`、`ext-manifest.json`、skill 的 front matter 由落地方自己带版本号演进，规则是只增不改。AIWS 的清单已经到第 5 版并且还在加能力，冻结容器不应该卡住它。
3. **不新加统一机制。** 不做“统一落地器”接口，用一张登记表加六条共同规则（§3.5）约束各落地方。新增类型 = 登记表加一行，并满足这六条。类型分流放在界面一侧（owner 定，Q5）。
4. **v0.4 里没做的，这一轮不实现**：公开的部分包、Load / Import 分离、包级签名与 Packager、商店、分成结算、Hybrid 应用（§3.8）。收录人和付费是 owner 专门问到的：它们的模型已经在 Repo 服务里（收录、证明、付费策略、收据，§2.10），缺的是安装器没有接上。结论是容器不用为它们改，要做的是把安装流程接到 Repo（L 组）。
5. **安装器的核心可用，缺的在外围。** 七阶段状态机、计划指纹、Scheduler CAS、staging 都已实现，并且比 v0.4 严格。要补三层：
   - 权限模型的缺口（S 组）。owner 定了这个阶段只有管理员能装（Q3），其中几项因此变简单。
   - 语义：“完成”只表示配置已发布、升级后不能回退、目标节点不核对（I 组）。
   - 各落地方自己的缺陷（X 组）。
6. **界面是最大的缺口：Desktop 上没有任何一处能真的安装、升级、卸载、启停一个 App。** 安装对话框的检查、计划、确认、提交全部接在 mock 上，真实的只有“上传并检查”和“跟踪一个已有任务”。Agent 模板和扩展工具包的导入也只有 CLI。
7. **装包只有两个入口（owner 定，Q5）：命令行，和系统统一的安装对话框。** 打开任何 `.pikg` 都进这个对话框，按类型分到各自的确认页（§3.6，U3、U4）。各应用里自己做的安装界面（AIWS 的“导入 .pikg”、Skills 页的装包）改成拉起它。现在没有任何地方为 `.pikg` 登记打开方式，文件管理器里它是“其他”类型，双击进预览。
8. **PIKG 的 reader 有五份、writer 有三份，收成 TypeScript 一份（websdk，浏览器可用）和 Rust 一份（`buckyos-api`）。**
9. **按手机用户评估。** 选包以 Zone 为主；从 Zone 选的包不应该先下载到手机再传回去（AIWS 和 Skills 页现在都是这么做的），要让服务端直接读（I7）。
10. **按来源显示安全等级，按“来源 + 类型 + 签名”算风险等级（owner 定，Q4、Q8，§3.13）。** 现在没有任何验签，要分出“可信签名、朋友的签名、自签、无签名”就得真的签和验，所以这一轮加上签包命令和验签（G 组）。发布到 BNS 和托管仍然不做。
11. **子包内容有两种形式，DirObject 是可选的（owner 12-01 定）。** 小的包继续用一整个 `tar.gz`；大的包（比如素材包）可以用目录对象加它引用的对象和 chunk，和上个版本重复的内容不用再传、再写。现在的实现只有 `tar.gz` 一种，目录对象形式是新增的（§3.2、P 组）。它直接带来的是安装更快；下载更快还需要安装器能按对象从网络取内容，这条路现在没有（L4）。
12. **清单里有四样东西现在没有**：aiws 的数据源包、素材包、模板分类，以及工作流类型。模板分类这一轮做（N2）；数据源包和素材包放下一轮，这一轮只出定义稿（owner 定，Q14）；工作流按清单放下个版本。清单里没有的 `ext_tools` 是现有类型，owner 定为“系统扩展”（Q15）。
13. **大小限制有，但不在格式里，在各落地路径里，而且互相不一致**：App 和扩展工具包实际上限 1 GiB，aiws 包 256 MiB，skill 包大约 750 KiB（§3.10）。
14. **按类型把八条流程梳理了一遍（§10），查出 24 处遗漏（M 组）。** 最大的三处：所有类型都没有上架和下架（§10.5）；装完以后改不了安装时选的任何选项（M3）；升级没有回退、卸载删不干净（I9、M4）。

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

- 包的托管、对别的 Zone 提供内容、发布到 BNS。签包和验签原先也列在这里，owner 答 Q4 以后进了范围（G 组）。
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
| dir object、package all named object | 不是这样。子包 payload 是一整个 `<子包>.tar.gz`，PackageMeta 的 `content` 指向这个文件的 chunk id。包里没有 DirObject，也不带文件级的对象和 chunk。容器支持 `objects/<objid>.json` 附加对象，但没有生产者。对象闭包的形式（`objects/` 加 `chunks/`）现在只出现在 aiws 模板里（在 payload 内部）和 `.bcanvas` | Q11 已定：两种形式并存，DirObject 可选（§3.2、P 组） |
| meta.jwt | reader 认 `APPDOC.jwt`，只解码不验签；CLI 不产生；安装协议 §2.3 定义的却是另一种形式（detached envelope） | 已定：保留 `APPDOC.jwt`，并且真的签和验（Q1、G 组） |
| 是否有大小限制 | 有，不在格式里，在各落地路径里，互相不一致 | §3.10 |
| 是否考虑了收录人的利益 | 模型有，在 Repo 服务里：收录证明，以及分享、下载、安装三种动作证明。安装器没有接上，不产生任何证明 | §2.10、§3.11、L 组 |
| 是否考虑了付费的逻辑 | 模型有，在 Repo 服务里：免费 / 付费策略、价格、收据。发布流程没有地方填价格，收据不验签，没有购买环节 | §2.10、§3.12、L 组 |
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
| （清单里没有）`ext_tools` | 现有类型，落到每个节点 | 已定：算系统扩展（Q15） |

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
  - 每个控件的 `component.json` 还能声明属性、数据绑定、事件、动作、依赖、给 Agent 的自述；composite 在清单第 4 版加了 `projections`、`media`、限时可见的 slot。代码里清单现在是第 5 版、HTML 宿主 API 是第 6 版（`core/src/types.rs`），README 的标题还停在第 4 版。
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

TypeScript 和 Rust 两份校验规则已有不一致。扩展工具清单上查到三处【转述】：`object_extensions` 字段只有 Rust 认，TypeScript 当成未知字段拒绝；保留命令表 Rust 多了 `xcall`、`site`；启动器里的构建机路径只有 TypeScript 查。`format.md` §5.1 却写着两份一致。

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

### 2.10 发行：Repo 服务

owner 记得的“发行相关的字段”主要在这里，不在 `BaseContentObject`。

`BaseContentObject`（AppDoc、FileObject、DirObject 都继承它）里和发行沾边的只有 `copyright`、`categories`、`tags`、`base_on`、`directory`、`references`。后两个的值类型 `Curator`、`Reference` 现在是空结构，没有代码读写。

发行模型在 Repo 服务，文档是 [Repo v2](<../doc/repo_service/Repo v2.md>)：

- **内容的两种状态**：已收录（只有 meta）和已持有（meta 加实体）。创作者自己的内容用 `store` 入库，直接是已持有，来源标成 `local`。
- **接口**：`store`、`collect`（收录 meta，可以带一条分享动作）、`pin`（持有实体，带一条下载动作）、`unpin`、`uncollect`、`add_proof`、`get_proofs`、`resolve`、`list`、`stat`、`serve`（对外提供内容）、`announce`（把 meta 发布到 BNS）。
- **证明**：收录证明 `InclusionProof`（收录人、收录到哪个集合、评分），以及 `ActionObject` 表达的分享、下载、安装三种动作，动作之间用 `base_on` 串成链。证明不随内容移除而删除，文档写明它是以后分成结算和信用推导的依据。
- **付费**：内容 meta 里的 `access_policy`（`free` 或 `paid`）和 `price`；`serve` 对付费内容要求收据；收据按内容名而不是内容 ID，同名内容升级不用重新买。

接上了多少：

| 环节 | 现状 |
| --- | --- |
| control_panel 对 Repo 的调用 | 只有 `store`（`app.publish`、`ext_tools.import`）和 `list`（扩展工具目录） |
| 安装器 | 不调 `collect`、`pin`、`add_proof`，不产生分享、下载、安装任何一种证明 |
| `announce` | 只写进一张待办表，BNS 没有接（文档自己写了） |
| 收据 | `serve` 只检查收据字段齐全、内容名一致，不验签（`repo_service/src/service.rs` 的 `validate_receipt`）；没有购买环节，也没有调用方 |
| 价格和访问策略 | 发布时写进 Repo 的 meta 只有版本、类型、AppDoc 对象 ID（`app_installer.rs` 的 `published_pikg_meta`），没有地方填价格，所以现在所有内容都是 `free` |
| App 的升级检查 | 走 DID resolver，不读 Repo |

## 3. 冻结内容

### 3.1 冻结前要收掉的七处不一致

| # | 不一致 | 处理 |
| --- | --- | --- |
| 1 | 协议定义的签名是 detached envelope，reader 认的是 `APPDOC.jwt`，owner 清单写的是 meta.jwt；都没有生产者 | 已定：`APPDOC.jwt`（Q1） |
| 2 | `agent_skills` 只在 TypeScript 是类型 | 已定：进 Rust 的 `AppType`（Q2） |
| 3 | `aiws` 的文档只写控件，实际还有模板 | F2、F5，照代码改文档 |
| 4 | 包身份：aiws 用 AppId，ext_tools 用清单的 `id`，skill 用客户端给的包名 | §3.4，XE2、XS2 |
| 5 | 同版本与降级：Repo 和 aiws 库拒绝同版本的新内容，skill 直接覆盖，aiws 库允许降级，App 拒绝降级 | §3.5 规则 4 |
| 6 | 子包内容的形式：owner 清单是对象闭包（dir object 加全部 named object），实现是整个 `tar.gz` | 已定：两种并存（§3.2、P 组） |
| 7 | 建立在某种类型之上的标准（花园、画报）没有声明的位置，靠 App 名和模板的 `meta` 约定 | Q13、N1、N2 |

### 3.2 容器 v1

冻结为现状，改动有五处：

- **签名 entry** 是 `APPDOC.jwt`（owner 定，Q1）：claims 就是 AppDoc 正文，由签名人的 key 签。安装协议 §2.3 从 detached envelope 改成这种形式，golden fixture 重出。reader 要真的验签，验不过的包拒绝（G2）。没有这个 entry 的包是“无签名（开发）”。
- **子包内容有两种形式**（owner 12-01 定），由内容索引条目的 `format` 区分：
  - `tar.gz`：现状。子包是一整个压缩文件，PackageMeta 的 `content` 指向它。小的包继续用。
  - `dir`：新增，可选。子包是一个 DirObject 加它引用的全部对象和 chunk，PackageMeta 的 `content` 指向这个 DirObject。包文件里对象放 `objects/`，chunk 放 `chunks/`，和 aiws 模板、`.bcanvas` 现在的放法一致。
  - 一个包里的每个子包各选各的形式。
  - 哪种落地形式接受 `dir` 写进登记表。第一个接受的是 aiws（素材包、模板）；App 的子包在节点上要解成目录运行，这一版仍只收 `tar.gz`。
  - 包文件本身仍然是完整自包含的。和上个版本重复的内容在安装时不再写一遍（named store 按内容寻址），这是这种形式直接带来的好处。下载时也不重传，需要安装器按对象从网络取缺的部分（L4），不属于容器。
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
| 系统扩展 | 扩展工具 | `ext_tools` | — | 有 |
| aiws | 控件（三种 kind） | `aiws` | — | 有 |
| aiws | 模板 | `aiws` | 分类：工作区、画布，以及 `paper` 这样的标准分类 | 有，没有分类字段（N2） |
| aiws | 数据源 | `aiws` | — | 没有（N4、Q14） |
| aiws | 素材包 | `aiws` | — | 没有（N5、Q14） |
| 工作流 | 工作流 | 新类型 | — | 下版本（N6） |

扩展工具单列为“系统扩展”（owner 定，Q15）：做它的主要是系统集成商，基于 BuckyOS 做企业应用时需要一些专用的命令行工具（集成商的角色见 [版本规划](<../product/BuckyOS 版本规划.md>)）。

花园和画报说明了一件事：领域和落地形式是两回事。花园属于 agent 领域，落地形式是 web 应用；画报模板属于 agent 领域，落地形式是 aiws 模板。所以登记表要有“建立在类型之上的标准”这一列，并定下标准写在哪里、包怎么声明自己符合它（Q13）。

**下层：落地形式**

冻结后的样子。这个阶段“谁能装”全部是管理员（owner 定，Q3，§3.7）。每种形式的大小上限见 §3.10。

| 类型 | payload 清单 | 作用域 | 落地方 | 谁能装 | 升级 | 卸载 |
| --- | --- | --- | --- | --- | --- | --- |
| `web` | 无 | 用户 | control_panel + Scheduler + node_daemon | 管理员 | 版本更高，确认页显示旧到新 | `apps.uninstall`，数据按 data_policy 处置 |
| `dapp` | 无 | 用户 | 同上 | 管理员 | 同上 | 同上 |
| `agent` | Agent 包（`agent.toml` 等） | 用户的模板库 | control_panel `agent_mgr` | 管理员 | 重新登记；自动更新的 Agent 跟随 | 新增（XA3）；仍被 Agent 使用时拒绝 |
| `agent_skills` | `SKILL.md` 的 front matter | 单个 Agent | 该 Agent 的服务（opendan） | 管理员，并且是这个 Agent 的 owner（§9.2 第 1 条） | 同 AppId 版本更高；计划列出新增、替换、移除 | `skills.remove`；被替换的内置 skill 当场恢复（XS4） |
| `aiws` | `aiws-manifest.json`、`component.json`、模板快照 | 用户的库 | aiworkspace | 管理员 | 版本更高（XW1）；工作区里的定义另由 `ext.upgrade` 升 | `ext.uninstall`；已引入工作区的定义不受影响 |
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
3. **记录同样的最小字段**：AppId、版本、`app_doc_object_id`、`pikg_digest`、安全等级和风险等级、确认人、时间，以及来源：谁转给我的、从哪个收录源来的，没有就留空（§3.11）。
4. **版本规则一致**：
   - 同 AppId 同版本、内容相同，返回已满足。
   - 同 AppId 同版本、内容不同，拒绝，要求换版本号。本地开发安装例外：允许覆盖，记录里标明（M1）。App 类现在的做法是把它当成升级装上去。
   - 版本更高是升级，确认页显示旧版本到新版本。
   - 版本更低默认拒绝。唯一的例外是显式“回到上一个版本”（owner 定，Q6，I9）。
   - 不同 AppId 撞了同一个短名（skill 名、ext_tools 的 `id`、命令名），必须显式确认替换，不能静默覆盖。
5. **每种类型都能卸载**，登记表写明删什么、留什么。
6. **安全等级和风险等级如实标注**（owner 定，Q4、Q8）：每个落地方用同一个函数算出这两个等级，在确认页显示，写进记录。等级怎么分见 §3.13。包里自称的发布者名字不当作可信信息展示，显示的是验过签的签名人。

现状对照：

| 规则 | App 类 | agent 模板 | agent_skills | aiws | ext_tools |
| --- | --- | --- | --- | --- | --- |
| 1 检查 | `apps.inspect` | 同左 | `skills.install_plan` | 没有单独的检查 | `ext_tools.plan` 只覆盖启用，不覆盖导入 |
| 2 绑定 | 有 | 没有 | `plan_digest` | 没有 | 没有 |
| 3 记录 | 有，确认人写错 | 缺确认人 | 包名、版本、digest；没有 AppId 和对象 ID | 没有 AppDoc 对象 ID | 没有发布者 |
| 4 版本 | 降级拒绝 | 没查 | 不比较 | 不比高低 | 管理员指定版本 |
| 5 卸载 | 有 | 没有 | 有 | 有 RPC，没有界面 | 停用 |
| 6 安全等级 | 有解析证据的快照，没有验签，界面没接 | 同左 | 没有 | `mode` 一列 | 没有 |

### 3.6 入口：打开一个 `.pikg`

owner 定：装一个 pikg 只有两个入口。命令行，参数里已经带了全部信息；或者系统统一的安装对话框（`sysdlg/app_installer`）。下面这些地方都进这个对话框：

- 文件管理器里双击或“打开方式”。安装作为内建的处理器登记，和内建 Preview 同一种做法。
- 对话框和 App Service 安装页里的“选择应用包”，用系统选择器。
- MessageHub 里收到的 `.pikg` 附件。
- 分享对话框对 `.pikg` 的提示，改成带着文件打开对话框。
- `/sysdlg/app_installer?identifier=…` 链接和 jump 动作（已有）。
- 各应用页面里的入口（Add Agent 向导的“安装其它模板”、设置里的扩展工具、AIWS 的“导入 .pikg”、Skills 页的装包），都拉起这个对话框，不再各做一套上传和确认。Skills 页是嵌入的 Web App，现在只被允许拉起文件选择器，要放开让它能拉起安装对话框。不经过包的操作不算装包，留在原处：把自己工作区的控件存进库，安装 Agent 起草的 skill 草稿。

对话框先检查，再按类型进各自的确认页：

| 类型 | 确认页显示 | 提交 | 完成后 |
| --- | --- | --- | --- |
| `web`、`dapp` | 现有的检查页和计划页：目标、组件、服务、权限、数据、环境变量、高风险参数、自动启动 | `apps.submit` | 任务页，“打开应用” |
| `agent` 模板 | 模板名、版本、带的 skill、权限、runtime 要求、高风险参数；更新时列出会跟着更新的 Agent | `apps.submit`（模板登记） | “用它创建 Agent” |
| `agent_skills` | 先选 Agent（只列自己的）；然后是 Skills 页现有计划对话框的内容：每个 skill、替换提示、缺的命令、风险 | 该 Agent 的 `skills.install_plan`、`skills.install` | “打开 Skills 页” |
| `aiws` | 包里的控件（kind）和模板；含 `html` 控件时的提示；库里已有的版本到新版本 | `apps.submit`（转 `ext.install`） | “打开 AI 工作区”“用模板新建” |
| `ext_tools` | 管理员才能继续；提供的命令、平台、大小、依赖与冲突、在线项；第二步选是否启用 | `ext_tools.import`，然后 `ext_tools.plan`、`ext_tools.set_desired` | “打开扩展工具” |

### 3.7 谁能装什么

owner 定（Q3）：这个阶段只有管理员能装，简单一点，以后按需要放开。

落实：

- 所有从包文件安装的动作都要求 Zone 管理员：App、Agent 模板、aiws 包、skill 包、扩展工具的导入和启用，以及上架和下架（L2）。
- control_panel 里用已有的 `require_control_panel_admin`（管理员，并且是 Control Panel 会话，不是某个 App 的 token）。aiworkspace 和 Agent 的服务怎么判断调用者是管理员，先由 T0-16 查清。
- 普通用户需要一个包时，由管理员替他装。App 的提交本来就允许管理员指定 `owner_user_id`；aiws 的 `installer` 模式允许 control_panel 装进别人的库。
- 不经过包的操作不受这条限制：把自己工作区的控件存进自己的库、安装自己的 Agent 起草的 skill 草稿。
- 非管理员打开一个 `.pikg`，对话框照常显示检查结果、安全等级和风险等级，停在“需要管理员安装”。
- 确认时沿用 Desktop 已有的 sudo 密码框，后端在提交时校验（I4）。

这条规则让 S 组里原来靠分档解决的几项变简单了：`LOCAL_DEVELOPER` 能不能自选不再是问题（S5），带容器参数的包总有管理员看过（S2）。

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

`dir` 形式的子包一个文件至少一个 chunk，entry 数 4096 的上限不够用。`dir` 形式的上限单独定为 100000，和 NDM 导入文件夹的上限一致（§8 第 14 条）。

### 3.11 收录人的利益（owner 的问题二）

**v0.4 的设计**：Curator 是应用的收录源或收录人，给 App 签发收录证明（Inclusion Proof，含分类、评分、审查信息）；AppDoc 里有 `curators` 列表；安装成功证明的 `details` 记下 referrer、curator、source；分成写在 AppDoc 的 `economics.revenue_split` 里（author、source、referrer 三方）。

**现状**：模型在 Repo 服务里已经有了（§2.10），安装这一侧没有接。

- Repo 能存收录证明（被收录内容的对象 ID、收录人、评分、收录到哪个集合、审查链接），也能存分享、下载、安装三种动作，并用 `base_on` 把它们串成一条传播链。Repo v2 写明这条链是以后“沿边分配利益”的依据。
- 安装器不往 Repo 写任何证明：收到别人分享的包不调 `collect`，装上以后不写安装动作。标识符来源的 `referrer` 参数收了不用；本地包来源没有这个参数；安装记录的 `proof_id` 恒为空。
- AppDoc 从 `BaseContentObject` 继承的 `directory` 字段，值的类型 `Curator` 是空结构。

所以现在的答案是：设计上考虑了，但一次真实的安装不会给收录人和分享人留下任何记录，以后想结算也没有依据。

**对冻结的影响**：容器不用改。收录关系不属于包的正文：AppDoc 由 owner 签，收录证明由收录人另外签发，指向内容的对象 ID。要做的是让安装流程留下记录（owner 定这一轮只留记录，Q12）：

1. 包可以随带证明。规范写明 `objects/` 可以放收录证明和分享动作（§3.2）。朋友转发一个从某个收录源拿到的包时，证明跟着包走。
2. 安装时把来源写进 Repo（L1）。包里带的或来源参数里给的收录证明和分享动作落盘；内容进了 named store 以后写下载动作；Activate 成功以后写安装动作，`base_on` 指向前一个动作。安装记录的 `proof_id` 填这条安装动作的 ID。
3. 本地包来源补一个可选的来源说明（I12）。[Sys Dlg](<../product/BuckyOS Sys Dlg.md>) 的公开参数里已经有 `ref`，语义是“不提高信任等级”。
4. AppDoc 的 `directory` 字段写明含义，或者标成保留（F1）。

这一版只留记录，不做结算。Repo v2 §1.2 也把结算和信用评分划给了上层的经济服务。

### 3.12 付费的逻辑（owner 的问题三）

**v0.4 的设计**：价格和分成写在 AppDoc 的 `economics` 里；购买凭证是独立的对象（买的是某个版本或版本范围）；支付方式有传统支付、USDB 合约自动分账、HTTP 402、离线授权；先锁定资金，内容取得并验证后再放款。

**现状**：模型在 Repo 服务里有一半（§2.10）。

- 有的：内容 meta 里的访问策略和价格；`serve` 对付费内容要收据；收据表；收据按内容名，同名内容升级不用重新买。
- 没有的：
  - 发布流程没有地方填价格和策略，现在所有内容都是 `free`。
  - 收据只查字段，不验签。
  - 没有购买环节。Repo v2 写明购买交易和收据签发归链上合约。
  - 安装器取内容不经过 `serve`，也不带收据。
  - AppDoc v1 没有 `economics`，只有 `presentation.license` 一个字符串。

所以现在装一个包，流程里不存在“付没付钱”这个检查点。

**对冻结的影响**：容器和 AppDoc 都不用改，因为 Repo v2 已经把这两样东西放在了包的外面：

- **价格**在发布内容的 meta 里，和 owner、author、内容名并列，不在 AppDoc 里。这个位置是对的：价格会变，放进 AppDoc 的话改一次价就改了 AppDoc 的对象 ID，而同一个版本的内容身份不应该变（规则 4）。
- **收据**是独立的对象，按内容名。离线转交一个付费的包时，收据可以作为 `objects/` 附加对象随包走（§3.2）；v0.4 对离线授权的说法也是“放进独立的授权区，不改变内容的 Object ID”。

冻结时把这两条写进规范就够了。初稿建议的“另立发售条款对象”不需要，Repo 的 meta 已经是这个角色。

有一个问题留到真正做付费的时候定：检查点只在取内容的时候（Repo v2 现在的模型，`serve` 验收据），还是安装时也要查。只在取内容时查的话，一个已经拿到手的付费包文件转给别人，对方可以直接装。

### 3.13 安全等级与风险等级（owner 12-01，Q4、Q8）

owner 的两条答复：信用积分算法能跑之前，按来源显示安全等级（可信签名、自签、无签名（开发）、朋友的签名）；区分风险等级，有代码的天然高一些，用一张“不同来源 + 不同类型 + 不同签名 = 风险等级”的表。下面三张表是我按这两条起草的，请过目（§9.2 第 2 条）。

**安全等级：看签名**

| 等级 | 条件 | 现在能不能判断 |
| --- | --- | --- |
| 可信签名 | `APPDOC.jwt` 验签通过，签名人是 AppDoc 的 controller，并且这个 DID 有权威的解析证据，或者是系统内置的发布者 | 不能。解析证据的判断已有，验签没有 |
| 朋友的签名 | 验签通过，签名人在安装者的联系人里 | 不能 |
| 自签 | 验签通过，签名人是本 Zone 的用户 | 不能 |
| 无签名（开发） | 包里没有 `APPDOC.jwt` | 能 |

签名验不过的包不算第五档，直接拒绝。随系统带来的包和预装的包不走这张表，记为“系统”。

**内容类别：看类型**

| 类别 | 哪些包 |
| --- | --- |
| 在节点上执行代码 | app service（script、docker）、Agent 模板、扩展工具 |
| 在受限的环境里执行代码 | 静态 web（浏览器里，自己的来源）、aiws 的 `html` 控件（浏览器里的 iframe）、数据源的同步程序（只能访问声明过的主机，下一轮） |
| 指导 Agent 做事的文本 | skill |
| 不含代码 | aiws 的 `declarative` 和 `composite` 控件、不带 `html` 控件的模板、素材包（下一轮） |

一个包里有几类内容时取最高的一类。owner 对下一轮两种包的判断也落在这张表上：素材包大而安全，数据源带的同步代码没那么安全。

**风险等级 = 内容类别 × 安全等级，再看来源**

| | 可信签名 | 自签 | 朋友的签名 | 无签名（开发） |
| --- | --- | --- | --- | --- |
| 在节点上执行代码 | 中 | 中 | 高 | 高 |
| 在受限的环境里执行代码 | 低 | 低 | 中 | 中 |
| 指导 Agent 做事的文本 | 低 | 低 | 中 | 中 |
| 不含代码 | 低 | 低 | 低 | 低 |

来源的作用：包是从消息附件或者链接来的，并且没有签名，风险等级提一档（不含代码的仍然是低）。从自己上架的货架、从 Zone 里自己的文件装，按表。

这两个等级这一轮用来做三件事：

- 安装对话框上显示。风险等级是高的，确认页把风险项单独列出来：权限、容器参数、要执行的东西。
- 写进安装记录（规则 3）。
- aiws：带 `html` 控件的内容进一个工作区时，风险等级是低的直接标成 `trusted`；不是低的，只有调用者能管理这个工作区时才标（也就是 11-13 Q32 的规则）。S3 按这条做。

不用它们做的事：不按风险等级拦截安装，能不能装只看是不是管理员（§3.7）。`NORMAL` 和 `LOCAL_DEVELOPER` 两个策略不再让人选，由安全等级决定：可信签名走 `NORMAL`，其余走 `LOCAL_DEVELOPER`。

信用积分算法做出来以后替换这三张表，记录里已经存下的等级不回头改。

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
| T0-14 | 加 `dir` 形式要动哪些地方（P 组的输入）：cyfs-ndn 里 PackageMeta 的 `content` 能不能指向目录对象；CLI 的 pack；两份 reader；staging 现在把整个包当一个文件对象存，`dir` 形式的内容怎么拆进 named store；aiworkspace 的对象存储和 named store 是什么关系。 |
| T0-15 | 签包用的密钥从哪来：CLI 现在手里有什么身份材料（`cli/core/identity.ts`），owner 的密钥在手机钱包里时怎么签；仓库里现成的 JWT 签发和验签代码有哪些。G1、G2 的输入。 |
| T0-16 | aiworkspace 和 Agent 的服务（opendan）怎么判断调用者是 Zone 管理员：token 里带不带，还是要问 control_panel。 |
| T0-17 | 联系人的 DID 和公钥存在哪，安装时怎么查一个签名人是不是“朋友”。G3 的输入。 |

### 4.2 F：冻结文档（Q 已全部答复，可以开始）

| 编号 | 做什么 |
| --- | --- |
| F1 | `doc/pikg/format.md` 改成 v1 规范：开头写冻结声明（版本、日期、兼容规则），补子包内容的形式（Q11）、不认识的 entry、签名 entry、`objects/` 附加对象的用途、MIME 类型，修正 Rust reader 的链接。 |
| F2 | 新增 `doc/pikg/types.md`：两层类型登记表（§3.3）、身份与版本（§3.4）、六条规则（§3.5）、新增类型的门槛（§3.9）、各类型的大小上限（§3.10）、收录与付费的挂接位置（§3.11、§3.12）。这是这些内容唯一的维护位置。 |
| F3 | `doc/pikg/README.md` 的权威表加 F2 一行；`aiws` 一行改成“控件与模板包”。 |
| F4 | 安装协议 §2.2 补 `aiws`、`agent_skills` 并指向 F2；生命周期文档 §5 改成全部类型。 |
| F5 | websdk `doc/modules/pikg.md`：`aiws` 一节写上模板，补 `init --composite`。 |
| F6 | 共用的样例与拒绝向量：每种类型一个最小样例包，加一组应当被拒绝的包，TypeScript 和 Rust 的测试读同一份。现在只有 AppDoc 有 golden。 |

### 4.3 S：权限模型的缺口（Q3 已定：只有管理员能装）

| 编号 | 规则 | 做法 |
| --- | --- | --- |
| S1 | 往 Zone 的 Repo 写包是管理员操作；输入是已经进 staging 的包，不是服务端路径 | `app.publish` 加管理员检查，入参改成和 `ext_tools.import` 一样的 staging handle；CLI 的 `app publish` 改成本地 `pikg pack` 后上传。连带 XE2 |
| S2 | 包里的 `container_param`、`start_param` 不能在没有管理员看到的情况下生效 | 只有管理员能装以后，这两项总会出现在管理员的确认页上：计划摘要单列（I10），Agent 模板的登记走确认（XA1） |
| S3 | 带 `html` 控件的内容进一个工作区时，按风险等级决定是否 `trusted`（§3.13） | `ext.add_from_template` 的提交不再因为 internal 加 import 一律给 `trusted`：风险等级低的给；不是低的，调用者能管理这个工作区才给。`ext.create_from_template` 的调用者是新工作区的所有者，不受影响 |
| S4 | 先确认，后分流 | I1 |
| S5 | 策略不由调用者选 | 只有管理员能装以后不再有越权的问题。`NORMAL` 和 `LOCAL_DEVELOPER` 改成由安全等级决定（§3.13），调用者传的 `policy` 只在命令行调试时保留 |
| S6 | skill 只有 owner 能装 | 撤销。owner 定：owner 名下其他 App 的 token 算 owner（Q9），维持现状 |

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
| I4 | 只有管理员能装（Q3）：`apps.submit`、`apps.install.confirm`、`apps.install.retry`、`apps.upgrade`、`apps.uninstall`、`app.publish` 用 `require_control_panel_admin`；提交时校验 sudo。非 App 类的落地方同样要求管理员 | T0-16 |
| I5 | `apps.install.status` 补齐恢复用的快照：计划和 AppDoc 的展示快照、commit point、`retry_of`、按提交边界算出的 `available_actions`（PRD §10） | T0-4 |
| I6 | 状态里分开“配置已发布”“已部署”“运行正常”，按 `DeploymentIdentity` 聚合节点上报（PRD §9、§10） | — |
| I7 | Zone 里的包直接进 staging：`apps.staging.finalize` 接受 Zone 路径，服务端读，不经浏览器 | nfs_server 的路径对象 ID（[nfs-server-file-objid-todo](nfs-server-file-objid-todo.md)） |
| I8 | staging 配额改成设置项，默认值按 T0-9；同一个 handle 不重复整包哈希（按 T0-8） | T0-8、T0-9 |
| I9 | 升级后的回退（owner 定，Q6）：不自动回滚。升级完成后保留上一个版本的包，不立刻解绑；提供“回到上一个版本”，这是唯一允许的降级，确认页写明数据不回退 | — |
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
| XS5 | 对话框里装 skill 包时，计划带上要检查的 runtime（现在 Skills 页的计划不带）。 |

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
| XW6 | `dev` 模式的直调只留给命令行，同样要求管理员；记录里写安全等级，不再用 `mode` 区分。 |

### 4.7 U：界面

| 编号 | 做什么 | 依赖 |
| --- | --- | --- |
| U0 | 把 `AppServiceMockStore` 背后的操作抽成一个 store 接口，加真实实现；mock 实现留给 e2e。对话框和页面的结构不改 | T0-4 |
| U1 | 安装对话框接真：检查、改配置（`apps.plan.recompute`）、确认、提交、任务（`status`、`cancel`、`retry`、`confirm`）；目标节点用真实节点清单 | U0、I5 |
| U2 | 来源改用系统选择器，去掉写死的 Personal Server 列表 | I7（没有它时先按现在的中转方式） |
| U3 | `.pikg` 的打开方式：文件类型（图标、类型名）、内建处理器、MessageHub 附件、分享对话框带文件 | F1 |
| U4 | 类型分流和四个非 App 确认页（§3.6）。对话框是命令行以外唯一的装包入口（owner 定，Q5）；非管理员停在“需要管理员安装”；显示安全等级和风险等级（G5） | T0-5、R1、R3、G4 |
| U5 | App Service：详情页的启停、升级（`apps.upgrade.check` 后进对话框）、卸载（含数据怎么处置）；首页任务条用真实任务 | U0 |
| U6 | 设置里的扩展工具：导入 `.pikg`；页面自己查管理员 | U4 |
| U7 | Agent 模板：Add Agent 向导的“安装其它模板”改成按钮；模板列表显示来源、版本、被哪些 Agent 使用，可更新、可删除 | XA3、U4 |
| U8 | AIWS：“导入 .pikg”改成拉起安装对话框，自己那套上传和安装删掉；库的卸载和版本；“按模板加画布”的入口 | U4 |
| U9 | Skills 页：装包改成拉起安装对话框，页面里的浏览器解析和计划对话框只留给草稿安装；嵌入的 Web App 放开拉起安装对话框的权限 | U4、XS1 |
| U10 | 手机：对话框各步在 375px 下的布局、返回键；iOS Safari 和 Android Chrome 实机 | U1、U4 |
| U11 | BuckyOSApp：`.pikg` 的文件关联，打开后存进 Zone 并拉起对话框 | Q10 |
| U12 | “我上架的包”：App Service 里加一页，列出自己上架的全部包（类型、版本、大小、上架时间），可以上架（用系统选择器选包）和下架 | L2 |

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
| N1 | 子类的声明（花园）：owner 定用声明的方式（Q13）。用 AppDoc 的 `categories`，写成 `["web", "garden"]`；`garden-template` 的 `app.json` 跟着改；Agent 浏览器的花园列表和 `site garden` 按子类找应用，不再靠 App 名的前缀。登记表上层写明标准文档在哪里（`garden-template/README.md`、Personal Site Protocol） | Q13 |
| N2 | aiws 模板分类：清单的模板条目加 `category`，清单版本加一。取值是 `workspace`（整个工作区，带权限设计，只用于新建）、`canvas`（画布，用于加进已有工作区），以及登记过的标准分类（`paper`）。`ext.list_library` 带出分类；Desktop 的“按模板新建”按分类分组。模板带权限设计这件事（`permissions.json`）补进 README 的模板一节 | Q13 |
| N3 | 画报模板的标准成文：角色块、`meta` 的字段、填法，现在分散在 `aiws-packages/paper/make.ts` 和手册 `topic_desk/references/paper.md` 里。写成一份标准，别人做的画报模板按它声明 `category: paper` | N2 |
| N4 | 数据源包：先出定义，实现放下一轮（owner 定，Q14）。要回答：包里带什么（表结构 `schema_id`、Source 定义、同步程序）；落到哪里（表和 Source 定义进工作区，同步程序是 Agent 的 `sync.*` 任务）；谁能装。同步程序在 Agent 的宿主上执行，带同步程序的数据源包不属于 §3.7 里“只影响安装者自己数据”的那一档 | Q14 |
| N5 | 素材包：先出定义，实现放下一轮（owner 定，Q14）。要回答：素材指什么（图片、图标、形状、背景、音频）；在库里怎么浏览；插进画布时是引用库里的对象还是复制一份；和字体包（`ext-fonts`，走扩展工具）的分界 | Q14 |
| N6 | 工作流类型：下个版本，按 §3.9 的门槛立项，本单不做 | — |
| N7 | 按标准跑检测器（owner，Q13：安装的时候还可以跑一些检测器，看必要的东西在不在）。这一轮只做最轻的一种：登记表给每个标准列出必需的东西，检查阶段核对在不在，比如花园的 `web/garden.json`、画报模板的角色块。更深的检测以后再做 | N1、N2 |

数据源包和素材包以后都是往 aiws 清单里加新的内容列表。清单“只增不改”（§0 第 2 条），所以它们晚于冻结不会破坏冻结。

### 4.10 P：子包的 `dir` 形式（owner 12-01 定的可选支持）

| 编号 | 做什么 | 依赖 |
| --- | --- | --- |
| P1 | 规范：内容索引条目 `format: dir` 的写法；`objects/`、`chunks/` 里的文件怎么命名；PackageMeta 的 `content` 指向 DirObject；文件对象是内联在目录对象里还是单独成对象；`dir` 形式的 entry 上限；一个包里两种形式混用的规则。写进 F1 | T0-14 |
| P2 | cyfs-ndn 的 package-lib：PackageMeta 的 `content` 允许指向目录对象。现在它继承 FileObject，`content` 只能是 chunk 或 chunk 列表 | T0-14 |
| P3 | CLI：子包可以在 `pikg.json` 里声明用 `dir` 形式，`pikg build`、`pack` 产出，`pikg info` 校验闭包完整 | P1 |
| P4 | 两份 reader 校验 `dir` 形式：每个对象的 ID、每个 chunk 的哈希、闭包完整、没有多余的对象。纳入 F6 的样例和拒绝向量 | P1、R1 |
| P5 | staging 和 Prepare：`dir` 形式的内容按对象和 chunk 写进 named store，已经有的跳过。这是“安装更快”落地的地方 | P1、T0-14 |
| P6 | 第一个接受 `dir` 形式的落地方是 aiws：`ext.install` 接受 `dir` 形式的 `aiws` 子包。素材包（N5）建立在它上面 | P4 |

App 的子包这一版仍只收 `tar.gz`：节点上要把它解成目录运行，docker 镜像子包本身就是一个大文件。要不要放开，等 P 组做完再看。

### 4.11 L：把安装流程接到 Repo（发行）

| 编号 | 做什么 | 依赖 |
| --- | --- | --- |
| L1 | 安装时留记录（§3.11）：包里带的或来源参数里给的收录证明、分享动作落盘；内容进 named store 后写下载动作；Activate 成功后写安装动作，`base_on` 串起来；安装记录的 `proof_id` 填安装动作的 ID。非 App 类的落地方同样在落地成功后写一条安装动作 | — |
| L2 | 自己的上架和下架（owner 定，Q16，§10.5）。上架：`buckyos app publish <pikg>`，包先进 staging，再 `repo.store`，来源记为 `local`，全部类型都收，记下上架的人。列出：Repo 的 `list` 能只列自己上架的 pikg，返回 AppId、版本、类型、大小、上架时间、上架人。下架：Repo 的 `unpin`，CLI 和界面各给一个入口，已经装上的不受影响。站在收录者角度的（把别人的包放上来给 Zone 里的人装）不做 | S1 |
| L3 | 规范写明证明和收据可以作为 `objects/` 附加对象随包走，安装器不认识的对象类型忽略并保留 | T0-13 |
| L4 | 按对象从网络取内容：安装来源是内容 ID 或 DID 时，先取 meta，比对 named store，只下载缺的对象和 chunk，再 `pin`。这是 `dir` 形式“下载更快”的前提，也是 Repo v2 里的 Downloader。现在服务端不取任何网络内容。这一轮只立项，不实现 | — |

### 4.12 G：签名与安全等级（owner Q1、Q4、Q8）

| 编号 | 做什么 | 依赖 |
| --- | --- | --- |
| G1 | 签包命令 `buckyos pikg sign <pikg>`：用当前登录身份的密钥签 AppDoc，写进 `APPDOC.jwt`。签名不改 AppDoc 的对象 ID，只改整包的 `pikg_digest` | T0-15 |
| G2 | 两份 reader 验签：`APPDOC.jwt` 对签名人的公钥验证，claims 和 `APPDOC.json` 一致，验不过拒绝。生产构建里保留“有没有签名、签名人是谁”（现在只在测试编译） | F1、R1 |
| G3 | 判断签名人是谁：本 Zone 的用户（自签）、安装者的联系人（朋友的签名）、有权威解析证据的 DID 或系统内置的发布者（可信签名） | T0-17 |
| G4 | 安全等级、内容类别、风险等级的计算放在 `buckyos-api` 一处；`apps.inspect` 返回；非 App 类的落地方用同一个函数；写进各自的记录 | G2、G3 |
| G5 | 安装对话框和 CLI 的确认摘要显示两个等级；高风险的单列风险项 | G4、U4 |
| G6 | 安装协议 §2.3 改成 JWT 形式，golden fixture 重出；`doc/pikg/types.md` 写进 §3.13 的三张表 | — |

## 5. 实施顺序

**第 0 步，先做的核对和不依赖别的任务的修正：**

- T0 全部。
- R1。
- U0 的接口和真实实现里只读的部分。
- XE1、XE3、XE5、XW3、I2、I3、I10。
- F5，以及 F1 里的链接修正。

**第 1 步：** F 组，出冻结文档；`dir` 形式的规范（P1）、签名和等级的规范（G6）和它一起出。问题已经全部答复，不用再等。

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

M 组（§10.6）按类型并进上面的包：dapp 的进 A 和 B，agent 的进 D 和 F，aiws 的进 G 和 H，扩展工具的进 E；M23 随 L2。P 组（`dir` 形式）、L 组（接 Repo，含自己的上架和下架）、G 组（签名与安全等级）另成三个包；P 组和 G2 排在 R1 之后，U4 等 G4。

**第 4 步：** U10、真实 Zone 验收、D 组。U11 后做（owner 定，Q10）。

## 6. 验收

| 编号 | 验收什么 |
| --- | --- |
| V1 | 每种类型“一包到底”，在真实 Zone 上：CLI 打包，Desktop 上从 Zone 选包安装，看到落地的证据，升级，卸载。八个包：静态 web、脚本 dapp、docker dapp、Agent 模板（并用它创建 Agent）、skill 包、aiws 控件包、aiws 模板包（`paper`）、ext_tools 包。 |
| V2 | 同样的流程在手机浏览器上走一遍。从 Zone 选包时，包的字节不经过手机（看网络请求）。 |
| V3 | 非管理员装不了任何包，对话框停在“需要管理员安装”；管理员每种类型都能装（Q3）。 |
| V4 | 同版本不同内容被拒；降级被拒；指纹不一致被拒；每种类型的记录里都有规则 3 的字段。 |
| V5 | F6 的样例和拒绝向量在 TypeScript 和 Rust 上结果一致；仓库里搜不到第三份 zip 解析。 |
| V6 | Desktop 上不再有“请用 CLI”这类提示。 |
| V7 | `doc/pikg/` 里提到的每个 RPC、路径、字段在代码里都存在。 |

## 7. 已知风险与不做的事

- **这一版验签名，但不验发布状态。** “可信签名”要求 DID 有权威的解析证据，而发布到 BNS 的命令还没有，所以这一档暂时只有系统内置的发布者够得着；第三方的包最高是“自签”或“朋友的签名”。
- **服务端不抓 URL**，维持不变。Desktop 上“输入链接”这个来源本单不做，CLI 的客户端下载照旧。
- **多节点**：I2 只核对目标，不解决“包按哪个节点选、Scheduler 把实例放到哪个节点”可能不一致的问题。
- **skill 的 `origin: local`**（Agent 直接写 `cmd_skills/`）是 owner 说过先不管的缺口，本单不动。
- **`references/`、plan skill、goal skill 不冻结进会话**是现状，升级 skill 包会影响进行中的会话。登记表里写明，是否要冻结另议。
- **aiws 的 `html` 控件在同源 iframe 里运行**是既有设计。本单只处理“谁写进去的才算 trusted”（S3）。
- **只有管理员能装**是这个阶段的简化（Q3）。多用户的 Zone 里，普通成员要装任何包都得找管理员，放开的时候要回头看 S 组。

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
9. （撤销。owner 定所有装包只走命令行和系统对话框，Q5；Skills 页的装包改成拉起对话框。）
10. Desktop 的“输入链接”来源和 Market 页不在本单。
11. 格式不设整包大小上限，上限按类型写进登记表；取值见 §3.10。
12. 登记表分两层：上层按 owner 清单的领域，下层按 `app_type`。
13. 模板分类的取值先定 `workspace`、`canvas`、`paper` 三个。
14. `dir` 形式的 entry 上限定为 100000，和 NDM 导入文件夹的上限一致；`tar.gz` 形式维持 4096。
15. `dir` 形式这一版只对 aiws 开放，App 的子包仍只收 `tar.gz`。
16. 收录和付费沿用 Repo v2 的模型：价格在发布内容的 meta 里，收据是按内容名的独立对象，都不进 AppDoc。
17. M6 的启动时自行处理规则适用于未声明迁移的应用及私有文件。单节点脚本应用可按 [App 升级生命周期](app-upgrade-lifecycle-todo.md) 声明受管 SQLite 迁移，由应用在准备入口完成转换和校验，平台负责写权交接与恢复。
18. 文档被撤销的已安装应用只提示，不自动停（M5）。
19. 签名验不过的包直接拒绝，不算一个安全等级。
20. `NORMAL` 和 `LOCAL_DEVELOPER` 不再让人选，由安全等级决定。
21. 上架和下架也只有管理员能做，和 Q3 一致。
22. 确认时沿用 sudo 密码框，后端校验。

## 9. owner 的答复（2026-12-01）

### 9.1 Q1–Q16（原话）

| 编号 | 问题 | owner 的答复（原话） | 落实在 |
| --- | --- | --- | --- |
| Q1 | 容器里的签名 entry | 保持appdoc.jwt | §3.2、G2、G6 |
| Q2 | `agent_skills` 进不进 Rust 的 `AppType` | 按你的建议 | R3 |
| Q3 | 谁能装什么 | 现在做这个阶段，还是只有管理员能装简单点。后面再根据需要放开。 | §3.7、S 组、I4 |
| Q4 | 没有签名闭环的这一版，未签名的包在界面上怎么装 | 在正式的信用积分算法能跑前，可以根据来源显示一下安全等级（可信签名、自签、无签名（开发）、朋友的签名） | §3.13、G 组 |
| Q5 | 类型分流放在哪里 | 选(a),所有的pikg安装要么是用命令行（参数里已经有了所有信息），要么就是一个系统统一的dlg处理安装 | §3.6、U4、U8、U9 |
| Q6 | 升级后新版本起不来怎么办 | 按建议 | I9 |
| Q7 | 冻结之后的兼容承诺 | 按建议 | F1 |
| Q8 | `ext.add_from_template` 带进来的 HTML 控件要不要按 11-13 的 Q32 判 `trusted` | 区分风险等级，有代码的风险等级天然要高一些（这个可以有个简单的表格：不同来源+不同类型+不同签名 = 风险等级） | §3.13、S3 |
| Q9 | 装 skill 时，owner 名下其他 App 的 token 算不算 owner | 算 | S6 撤销 |
| Q10 | BuckyOSApp 打开 `.pikg` 放不放进这一轮 | 按建议 | U11 后做 |
| Q11 | 子包内容的形式 | DirObject应该是可选支持（过去的一些小的pikg还是可以继续用tar.gz）。我在考虑有一些素材包可能很大，如果和上个版本有重复的内容，不管是下载还是安装都可以更快一点。 | §3.2、P 组 |
| Q12 | 收录和付费这一轮做到哪 | 按建议 | L1、L3 |
| Q13 | 建立在类型之上的标准（花园、画报）怎么声明 | 按建议，实际上安装的时候，还可以跑一些检测器，看看一些必要的东西是否在。这个就是安装器往深了做了。 | N1、N2、N7 |
| Q14 | 数据源包和素材包放不放进这一轮 | 放下一轮，素材包是典型的大是安全的扩展。数据源带的同步代码反而没那么安全 | N4、N5、§3.13 |
| Q15 | 清单里没有 `ext_tools`，它归到哪 | 这个算系统扩展。之前有文档讨论过。这个基本是系统集成商在做：基于buckyos构造的一些企业应用需要一些专特定的cli工具。 | §3.3 |
| Q16 | 上架和下架这一轮做到哪 | 这个上架下架是站在收录者角度来做的，现做自己的上架和下架吧（repo server要有接口能list自己上架的所有pikg） | §10.5、L2、U12 |

“按建议”的四条，建议的内容是：Q6 不自动回滚，保留上一个版本的包，允许显式回到上一个版本；Q7 只做兼容变更，破坏性变更升 `package-meta.v2`，两版并存至少一个发布周期；Q10 后做；Q12 只留记录，不做购买、验收据和结算。

### 9.2 答复带出来、要 owner 过目的

这几条是我照答复往下落实时自己定的，不对请直接改。

1. **“只有管理员能装”的范围（Q3）。** 我按“所有从包文件安装的动作”来做，不经过包的不算（把自己工作区的控件存进库、装 Agent 起草的 skill 草稿）。有一处别扭：skill 包要装到某个 Agent 上，Agent 的服务只认它的 owner，所以实际条件成了“既是管理员、又是这个 Agent 的 owner”。管理员替别人的 Agent 装 skill 包，这一版做不到。
2. **§3.13 的三张表是我起草的。** 你给了四个安全等级和“来源 + 类型 + 签名”的原则，具体哪一格是高、中、低是我填的。两处判断请特别看一下：静态 web 算“在受限的环境里执行代码”；朋友的签名比自签高一档风险。
3. **要分出四个安全等级就得真的验签，所以这一轮多了签包和验签（G 组）。** 这比初稿的范围大。“可信签名”一档要求 DID 有权威的解析证据，发布到 BNS 的命令还没有，所以这一档暂时只有系统内置的发布者够得着。
4. **“朋友的签名”里的朋友，我按“安装者的联系人”理解。** 联系人的公钥从哪查由 T0-17 确认；查不到的话这一档这一轮显示不出来。
5. **“自己的上架和下架”（Q16）我理解成作者一侧：** 把自己做的包存进本 Zone 的 Repo、列出来、撤下来。它不包含让别的 Zone 能取到这个包，那需要对外提供内容和发布到 BNS，这一轮没有。所以上架以后，别人拿包仍然是手递文件。谁能上架我定成管理员，和 Q3 一致。
6. **Q8 的落实。** 你答的是用风险等级，没有直接说模板带进来的 HTML 控件要不要收紧。我定成：风险等级低的直接可信，不是低的按 11-13 Q32 的规则（调用者能管理才可信）。
7. **Q15 你说“之前有文档讨论过”，我没找到是哪一份。** 登记表里我引的是《版本规划》里集成商的角色。如果另有一份专门讲系统扩展的文档，告诉我名字，我把它链上。

### 9.3 实施后 owner 的裁决（2026-12-02，对 §11.5、§11.6 的答复）

| 编号 | 问题 | owner 的答复（原话） | 落实 |
| --- | --- | --- | --- |
| D1 | Agent 不能再自己装包 | 这个很重要，我们的原则是用户的默认agent(默认现在还没机制，但大部分用户只有1个）可以代表自己做几乎一切操作。这个场景上就是看安全等级，pikg里最危险的等级一定需要用户输密码，否则Agent就可以装。 | 管理员的任意读写 Agent 可以不输密码装风险不是“高”的包；“高”的要主人输密码（规则 A，§11.9） |
| D2 | 内置发布者的公钥 | 系统要有一个trust publisher设置，我记得repo server之前的文档里好像讨论过这个 | 用 config_feed 已有的发布者信任表 `system/publisher_trust`（领域 `pikg`），去掉抄的内置名单（§11.9） |
| D3 | 第五个安全等级 `stranger` | OK | 维持 |
| D4 | CLI 会话算 sudo | OK | 维持 |
| D5 | `agent.toml` 合并丢注释 | 好 | 引入 `toml_edit` |
| D6 | 多节点的扩展工具分发（XE6） | 好 | 实施，含节点读对象的权限 |
| D7 | 只读 Agent 装 skill 包 | 只读agent不能装包，需要用户（或则别的agent）给他装 | 只读 Agent 自己不能装；主人或主人的其他 Agent 给它装 |

## 10. 各类型的流程梳理

owner 12-01：冻结设计要基于已知的每种类型，把流程写清楚，覆盖开发、打包、上架、安装、升级、管理、卸载、下架，用它检查有没有遗漏。

下面每种包一张表。“现在怎么走”是读代码得出的；“缺口”一列里带任务编号的已经有任务，不带的汇总成 M 组（§10.6）。有些类型装上以后还要再走一步才起作用（引入工作区、创建 Agent、启用），表里多一行“使用”。

### 10.1 dapp：web-app、app service、秘密花园

**web-app 和 app service**

两者流程相同，差别只在节点上：静态 web 没有运行实例，由网关直接提供目录；script 和 docker 要起容器。

| 流程 | 现在怎么走 | 缺口 |
| --- | --- | --- |
| 开发 | 开发者用自己的工具链构建，pikg 不跑任何构建。`buckyos pikg init` 生成 `dapp_meta/app.json` 和 `pikg.json`，再手工补服务端点、权限、展示信息、窗口声明。三种 kind：static-web（子包是构建出的目录）、script（带 `buckyos_script.json` 的目录）、docker（`docker image save` 的结果，镜像 Id 记作 digest） | `pikg doctor` 只做本地检查，不知道目标 Zone 能不能装 |
| 打包 | `pikg build` 生成快照 `dapp_dist/`，`pikg pack` 打成 `.pikg`，`pikg info` 离线校验。本地试装是 `app fetch --plan` 再 `app install --plan --policy local-developer` | 不签名。同一个版本号重新构建一次，AppDoc 里的时间戳变了，对象 ID 就变了，安装时被当成升级（M1） |
| 上架 | 只有 `buckyos app publish`：control_panel 读自己节点上的一个目录，重新打包，存进本 Zone 的 Repo，结果标成“候选”，不签名，不发布 DID | 进了 Repo 也没人读：App 的安装和升级检查都走 DID resolver。签 AppDoc、让别的 Zone 能下载、发布到 BNS，三件事都没有命令。AppDoc 里没有 `source_url`，别的 Zone 就算解析到了 DID，也只能按内容 ID 去取（§10.5、M23；S1） |
| 安装 | staging、`apps.inspect`、`apps.submit`、七阶段、Scheduler、node_daemon（§2.4） | §2.4 列的缺口；Desktop 上走不通（U1） |
| 升级 | `app upgrade`（先 `apps.upgrade.check`），或者对已安装的应用再 `app install`。是不是升级看 AppDoc 的对象 ID，不看版本号；降级保护比的是 resolver 的文档版本。安装参数从已装的那一份继承。Scheduler 在一个事务里覆盖 spec，主机名、序号、数据目录都不变。节点上先备好新镜像或新包，再删旧容器，再起新的 | 没有回退：旧 spec 不保存，“已回滚”这个状态从来不会被设置（I9、Q6）。任务在 Scheduler 发布配置时就算成功，节点上部署或启动失败只能在 `apps.status` 里看到（I6）。新版本多了一项必需权限时升级被拦住，而 CLI 的 install 和 upgrade 不接受安装参数，没有办法补授权（M2）。应用没有地方声明数据迁移（M6）。websdk 的 `app.md` 写着“健康才算成功、失败会回滚”，与代码不符（M24） |
| 管理 | 启动、停止、重启；谁能用（可用性）；分享策略；App 登录；通知开关 | 安装时选的权限、挂载、环境变量、对外暴露、目标节点，装完以后都改不了：同一个 AppDoc 再提交，直接返回“已满足”（M3）。快捷域名只有 Scheduler 的 RPC，没有任何调用方。没有“自动启动”的开关。可用性、分享、App 登录没有 CLI |
| 卸载 | `app uninstall --data retain` 或 `--data delete`：先停，标成 Deleted，解绑包，按策略处置桶。还被 Agent 绑定的 runtime 拒绝卸载。spec、安装记录、主机名分配都保留，重装时复用 | `--data delete` 删不掉默认数据目录和脚本的实例卷；要删的路径只认写死的 `/opt/buckyos/` 开头；删除在 control_panel 所在的节点上执行，不是跑应用的那个节点；节点上的镜像和包不清理；卸载把可用性重置成“拒绝”，重装以后不会恢复成应用声明的访客可用（M4） |
| 下架 | 没有命令。Repo 有 `unpin`、`uncollect`，没有调用方。把一个 DID 文档标成撤销或墓碑，现在只有群文档有写入方 | 文档被撤销以后只挡新的安装和升级，已经在跑的实例没有任何代码去处理（M5） |

**秘密花园**

花园就是一个名为 `garden-<name>` 的静态 web 应用，AppDoc 的 owner 是用户本人，`www` 端点不对访客开放。它没有专用的安装路径。

| 流程 | 现在怎么走 | 缺口 |
| --- | --- | --- |
| 开发 | 主人在 Agent 浏览器里“新建花园”，发出一条固定格式的消息；Agent 在 Work 会话里复制 `garden-template`，改 `web/garden.json`，用 `site preview` 预览 | — |
| 打包、安装 | 通用路径：`pikg build`、`pack`，`app fetch` 和 `app install --policy local-developer` | 没有声明自己是花园的位置（N1） |
| 使用 | 装完以后还要 `site garden grant`，授权它读哪些来源，记在 `spider.json.gardens` 里。谁能打开花园由 App 的可用性决定 | Desktop 列花园用的正则不带点号，而 `apps.list` 返回的 AppId 是 `garden-<name>.<owner>.bns.did`，对不上【转述，没有运行验证】（M7） |
| 升级 | 改读哪些来源是重新授权，不是新版本。改标题、栏目、代码是应用的新版本，走通用的升级。`site upgrade` 是另一回事：它是阅读站点和来源的升级请求，不是应用版本机制 | — |
| 卸载 | 先 `apps.uninstall`，再 `site garden revoke`，两步互相不知道 | 卸载不撤授权；以后同名重装，不用重新授权就能读（M7） |

### 10.2 agent：模板、skills

**Agent 模板**

| 流程 | 现在怎么走 | 缺口 |
| --- | --- | --- |
| 开发 | 复制 Jarvis 的 `agent/` 目录起步：`agent.toml`、提示词、`behaviors/`、三类 skill、`goal_checks/`、`goal_jobs/`。`debug_jarvis.sh` 在一个已有的 Agent 上前台调试，`opendan --dev` 可以脱离 Zone 跑 | 没有脚手架（XA5）。`agent.toml` 和 behaviors 只在 Loader 启动时检查，打包和登记时都不查（M8）。包里的 `readme` 和测试文件会被同步进每个 AgentRoot |
| 打包 | 手写 `dapp_meta`，`pikg build`、`pack`。内置的 Jarvis 由 devkit 在系统构建里打包 | CLI 没有针对 Agent 包的校验 |
| 上架 | 内置模板写在系统的启动模板里，全 Zone 可见。用户登记的模板只有登记人自己看得到。`app publish --app-type agent` 能把包放进 Repo，但登记只收本地包，Repo 里那份没人读 | 没有全 Zone 可见的非内置模板，也没有跨 Zone 的分发（§10.5、M23） |
| 安装（登记） | `app fetch --plan` 再 `app install --plan`，未发布的模板要 `--policy local-developer`。记录在 `users/<owner>/agent_templates/<app_id>`，每人每个 AppId 一条 | 不绑定确认，而且在产品准入和降级保护之前就返回了（S4、I1）。Desktop 没有界面（U7） |
| 使用（创建 Agent） | Add Agent 向导或 `agent.create`：名字、资料、权限模式、runtime、是否跟随模板更新、消息通道。系统按模板重打一个包，装成这个 Agent 的 runtime | CLI 没有创建 Agent 的命令 |
| 升级 | 再登记一次同 AppId 的包。对象 ID 不同就算更新，不比版本，旧版本也算。开了自动更新、状态就绪的 Agent 重建 runtime；Loader 启动时逐文件同步，Agent 自己改过的文件保留，装过的 skill 不动。失败只记日志，10 分钟后的下一轮再试。进行中的会话保持已冻结的内容，只有 UI 会话会在压缩或空闲以后重新冻结 | 模板里去掉的文件不删（XA4）。钉住版本的 Agent 没有手动更新的入口，“是否跟随更新”创建以后改不了（XA6、M10）。`agent.toml` 按整个文件比对，本地改过一行，以后就收不到模板里的新设置（M9）。Goal 的定义不在模板里，是服务程序里的常量，随 Agent 服务升级，不随模板。状态和记忆的格式没有迁移代码。不能回到上一个模板版本 |
| 管理 | `agent.update` 只能改群聊、HomeStation、自动分享、runtime 开关；另外可以改资料、消息通道、主 Agent。skill、Goal、同步任务在 Agent 自己的服务上管 | 权限模式、是否跟随更新、角色补充、桌面入口，创建以后都改不了；不能换模板，不能改名（M10） |
| 卸载 | `agent.delete`：删 spec、密钥、设置、资料，卸载 runtime（数据保留），释放名字。AgentRoot 留在盘上，同名重建时被归档 | 没有“连数据一起清掉”的选项。模板本身删不掉（XA3） |
| 下架 | 没有 | — |

**skills**

| 流程 | 现在怎么走 | 缺口 |
| --- | --- | --- |
| 开发 | 在 `cmd_skills`、`plan_skills`、`goal_skills` 下按 `<名字>/SKILL.md` 写，可以带 `references/`。Agent 也能产出草稿（`skills_drafts/`），主人看过以后安装。`pikg doctor` 跑 lint | 文档和注释里还留着 `tools/`、`install.toml` 的旧说法（M24） |
| 打包 | `pikg init --kind agent-skills`、`build`、`pack`、`info` | lint 只在 `doctor` 里跑，`build` 和 `pack` 不跑。带 `tools/` 的包能打出来，到 Agent 那里才被拒（M11） |
| 上架 | 没有。`skill install <did>` 被 CLI 明确拒绝，`app publish` 不认这种类型。另一条分发的路是放进 Agent 模板 | quickstart 和开发指南写着可以经 `app publish` 和 DID 安装，与代码不符（M24）；§10.5、M23 |
| 安装 | CLI 或 Skills 页，来源有本地包、网址、目录、草稿四种；`skills.install_plan`，确认，`skills.install`。计划里列出缺的命令和能提供它们的扩展包，只提示不拦 | XS1、XS2。计划读的是存下来的 runtime 记录，没探测过的命令显示成“缺”，冻结会话时的口径正好相反 |
| 升级 | 再装一次同名的包：目录内容整体替换，禁用状态和 UI 集合保留 | 不比版本（XS2）。新版本去掉的 skill 留着（XS3）。没有升级提示，不能回到上一版 |
| 管理 | 启用、禁用；UI 集合；自我改进的三个开关；按 runtime 看命令齐不齐 | 自我改进的开关、把 UI 集合恢复成模板默认，这两样只有网页有，CLI 没有（M12） |
| 卸载 | `skills.remove`：删目录、记录、禁用状态，移出 UI 集合。只能删装上去的；模板带来的和本地写的只能禁用 | XS4。不能按包一次删掉它带来的全部 skill（M12） |
| 下架 | 没有 | — |

### 10.3 aiws：控件、模板、画报、数据源、素材

**控件**

| 流程 | 现在怎么走 | 缺口 |
| --- | --- | --- |
| 开发 | Desktop 里“新建控件”，或者把选中的 Block 定义成控件；CLI `buckyos aiws build`、`pull`（可以 `--watch`、`--dry-run`）。源码放在 `/home/<owner>/AI Workspace/<工作区>/controls/<名字>/`，`ext.build` 一次 Commit 生效。预览靠插入实例和设计 / 运行模式切换 | README 落后于代码：清单已经是第 5 版、HTML 宿主 API 是第 6 版，README 多处还写第 4 版（D 组）。Desktop 没有“只检查不提交”的按钮 |
| 打包 | 三种做法：服务端 `ext.pack`（Desktop 的“导出为 .pikg”）；CLI `aiws ext-export --pikg`；手工 `pikg init --kind aiws-controls`、`build`、`pack`。依赖的控件自动带齐，放进同一个包 | `ext.pack` 打包时不做 bundle 校验，CLI 的 pack 和安装时才做。包不签名。没有跨包依赖，同一个控件会被复制进多个包。升级用的迁移规则不随包走（M13） |
| 上架 | 没有。只能把文件交给对方：`ext.pack` 的产物在导出桶里只留 7 天；`app.publish` 明确拒绝 aiws 包；Repo 里没有 aiws | M23 |
| 安装 | 都落到“我的库”，三条路：Desktop“导入 .pikg”和 CLI `aiws library install`（dev 模式，直调服务）；`buckyos app install`（经前门，installer 模式，要求信任就绪）。另有一条不经库的跨 Zone 路：`library bundle` 导出，再 `ext-import --bundle` | 未签名的包走前门能不能过信任检查没有走通过（T0-11）。库不比版本高低（XW1）。aiws 包不允许预装（M14） |
| 使用 | `ext.import` 把库里的控件引入工作区：建定义实体和源码快照，此后工作区不再依赖库。HTML 控件要求对定义有 `manage` | 工作区里没有“引入过哪些包”的记录，只有每个定义上的 `provenance` |
| 升级 | 新版本进库时替换旧版本，不通知任何工作区。工作区里按定义逐个升级：`ext.upgrade` 带迁移规则，先试运行；有实例不兼容时整次升级失败，什么都不提交 | 没有“全部升级”，库变了也没有提示（M15）。Desktop 判断“有新版本”用的是“不相等”，旧版本也会被当成升级（XW1）。没有来源记录的定义（本地构建的、随模板进来的）只能强制升级 |
| 管理 | 库：列出、安装、卸载，没有按包的设置。定义：源码目录、构建、固定到插入目录、权限条目。实例：属性表单、数据绑定、事件处理、动作 | HTML 控件的“信任”只能用 RPC 设，Desktop 没有入口（M16）。库里记的 `mode`（dev 或 installer）不影响任何行为 |
| 卸载 | `ext.uninstall` 把包从库里删掉，已经引入工作区的定义和实例不受影响。从工作区删定义是普通的删除，还有实例时被引用关系挡住 | Desktop 没有库的卸载入口（U8）。卸载后工作区里的定义还指着这个包，之后升级会报找不到 |
| 下架 | 没有上架，也就没有下架 | — |

**模板，以及画报模板**

| 流程 | 现在怎么走 | 缺口 |
| --- | --- | --- |
| 开发 | 先做出一个普通工作区，再导出：Desktop“另存为模板”、CLI `aiws template export`、RPC `ext.export_template`。可以带参数、要清空的表、`meta`。管理者导出时带上权限设计（组、条目、宏绑定） | `meta` 和“连带哪些数据”只有直接调 RPC 才能设，Desktop 和 CLI 都没有（M17）。没有分类字段（N2）。超过 32 MiB 的音视频是多 chunk 的，进不了模板，导出会失败（P 组的 `dir` 形式能解决） |
| 打包 | 可以和控件同包，也可以只有模板；模板需要的控件自动带上。画报包由 `make.ts` 生成，构建脚本用 Python 打成 `.pikg` | 画报包的打包是第三份 writer（R4） |
| 上架 | 同控件，没有 | M23 |
| 安装 | 同控件，进“我的库”。画报包没有系统级的安装步骤：Agent 在 Topic 活动开始前比对版本，不一样就 `aiws library install` | 主人的 Agent 从不跑 Topic，就永远拿不到画报包；比对用的是“不相等”，镜像里的旧包会替换库里的新包；aiws 包不允许预装（M14） |
| 使用 | 新建工作区（Desktop、CLI），会加载权限设计；往已有工作区加画布（只有 CLI 和 Agent），不加载权限设计 | Desktop 没有“加画布”的入口（U8）。没有模板的预览图。Desktop 自带的四个模板是客户端代码，不是库里的模板（M19） |
| 升级 | 新版本只影响以后的创建。已经建出来的工作区和画布不记录自己来自哪个模板、哪个版本，没有重新套用或合并 | 这是不是要的行为需要定（M18）。用同一个 seed 再加一次时，返回的 id 是按新版本算的，在旧画布里可能不存在。随模板进来的控件定义没有来源记录，不会提示升级 |
| 管理 | 库里只能列出 | 不能单独删除一个模板 |
| 卸载 | 整包卸载，控件和模板一起；已经建出来的工作区和画布不受影响 | Desktop 没有入口（U8） |
| 下架 | 没有上架，也就没有下架 | — |

**数据源：现在不是包**

现在怎么建一个数据源：

- 网址或别的工作区的发布链接：Desktop 里“作为数据链接”，直接建出一个带 `source` 的数据实体并刷新。
- Zone 里的文件加同步任务：由 Agent 来建。它建表、写同步程序、`agent-session sync try` 试跑、`sync put` 登记；密钥只能由主人本人填。Desktop 上只能看任务、启停、填密钥，不能新建。
- 同步程序是一段 Deno 脚本，放在 AgentRoot 的 `sync/<task_id>/`，由 Agent 的宿主运行。它只能访问任务声明过的主机，没有文件、环境变量和子进程。

所以一个数据源包要带五样东西：表结构（`schema_id` 和字段）、Source 定义、同步程序、声明的主机和时间表、密钥的名字（不带值）。落地要跨两个服务：表和 Source 进工作区（只有工作区 owner 能设 Source），同步任务进 owner 的某个 Agent。

做定义稿（N4）时要回答的：

- 安装时选哪个工作区、哪个 Agent。
- 升级时程序换了，主机清单变了要不要重新确认。
- 卸载时表里已有的数据留不留，同步任务是停用还是删除。
- 表结构现在的规则是“最早建的那张表定义这个 schema”，没有登记处；包带来的表结构和已有的同名 schema 冲突时怎么办。

**素材包：现在没有**

现状：

- 素材是工作区里的 asset 实体，指向 named store 里的文件对象。没有跨工作区的素材库，也没有从别处挑素材的选择器。
- 形状（20 种）和图标（8 个）是内置的固定集合，不是数据。
- 单个素材上限 32 MiB；音视频可以到 2 GiB，但是多 chunk 的，现在进不了任何包。
- 配额按工作区算，不看底层有没有去重。

所以素材包适合用 `dir` 形式的子包（P 组）：一个目录对象，每个素材一个文件对象，大文件用 chunk 列表。库里按包保存，引用 named store 里的对象不复制；插进画布时建一个 asset 实体指向同一个对象。

做定义稿（N5）时要回答的：

- 素材指哪几种：图片、图标、贴纸、背景、音频、视频。
- 清单里每个素材带什么：分类、标签、缩略图、授权说明。
- 插进画布时计不计工作区的配额。
- 素材怎么挑：插入目录里加一个“素材”页签，按包、分类浏览。
- 包卸载以后，已经插进画布的素材不受影响（对象已经被工作区绑定），这一条要写明。

### 10.4 扩展工具

owner 问：扩展工具也是通过 pikg 扩展的吗，形式是不是既有本地文件也有 Docker 卷。是的。包是 `app_type: ext_tools` 的 pikg，每个平台一个子包。节点上有三样东西：

- **宿主目录 `$BUCKYOS_ROOT/tools`**：每种系统都有，包解在这里（`bin`、`store`、`versions`、`installs`、`staging`、`online`）。宿主上的 Agent 和系统服务直接用它。
- **Docker 卷 `buckyos-tools`**：每个节点一个，容器里只读挂在 `/opt/buckyos/tools`。在 Linux 上它是对宿主目录的 bind，和上面是同一份文件。在 macOS 和 Windows（WSLC）上它是一个独立的卷，里面装的是 Linux 的 payload，由节点通过工作镜像里的同一套安装引擎往里装。所以这两种系统上同一个包要装两遍：本机平台的装进宿主目录，Linux 的装进卷。
- **种子镜像 `paios/exttool`**：不是 pikg。里面是预热好的 uv、deno 缓存，加上 ext-core、ext-fonts 的 payload 压缩包。卷新建时把它的内容拷进去一次，以后不再用。

| 流程 | 现在怎么走 | 缺口 |
| --- | --- | --- |
| 开发 | `pikg init --kind ext-tools` 生成本机平台的骨架：`ext-manifest.json` 和 `payload/<平台>/` 下的 `bin`、`smoke`、`store`。加一个平台要手工改三处。官方包有自己的构建脚本，ext-core 的 macOS payload 只能在 Mac 上构建 | 没有“加一个平台”的命令 |
| 打包 | `pikg doctor --catalog <目录>` 查清单、payload、依赖和命令冲突；`build`、`pack`、`info` 都校验 payload | TypeScript 和 Rust 两份校验有三处不一样：`object_extensions` 字段只有 Rust 认；保留命令表 Rust 多了 `xcall`、`site`；启动器里的构建机路径只有 TypeScript 查【转述】（R5） |
| 上架 | 官方包：CI 按 tag 构建五个平台、冒烟、打包，传到 R2 和 GitHub Release；产品构建把版本钉进 `bin/ext-tools/ext_tools.json`，作为种子随安装包走。进一个 Zone 有两条路：`ext-tools import`（管理员，原样导入）和 `app publish`（服务端目录重新打包） | 第三方的包没有任何发现途径，只能手递。官方的新版本到不了已经装好的 Zone：没有代码去读发布目录，系统升级带来的新种子也不覆盖已有安装记录的包。已装的 Zone 要升级 ext-core，只能管理员自己拿到 `.pikg`（6.8 GB，只放在 R2 上）再导入（M20） |
| 安装（启用） | 管理员 `ext-tools enable` 或在 Desktop 上点启用：算出计划（连带依赖，查冲突），写期望状态；Scheduler 投影到每个节点；节点 15 秒一轮，取包、解到暂存目录、校验、冒烟、原子切换。失败时旧版本不动，退避重试 | 节点按包 id 的字母顺序装，不按依赖顺序（M21）。XE1 到 XE6 |
| 升级 | 期望状态里存的是具体的版本，Repo 里来了新版本节点不会动。管理员再 `enable` 一次，缺省取最新。节点保留上一个版本的目录，切回去不用重新下载 | Desktop 只有“升级到最新”，没有选版本和回退；没有新版本提示 |
| 管理 | 启用、停用、选版本、在线项的下载与重试、每个节点的状态。检查命令在 Agent 一侧：`xagent runtime ext-tools check` | 不能只在部分节点启用。文档里写的 `ext-tools check --full` 没说是哪个程序，`buckyos ext-tools` 没有这个子命令（M24）。Desktop 上“哪些 skill 用到它”读的是旧的平铺文件布局，现在的目录布局读不到（M22） |
| 卸载（停用） | `ext-tools disable`，还有包依赖它时拒绝。节点删掉启动器、指针、全部版本目录，以及不再被任何包声明的在线项。Repo 里的包留着，期望记录标成停用也留着 | — |
| 下架 | Repo 有 `unpin`、`uncollect`，没有任何调用方；`ext-tools` 没有删除包或版本的命令。Repo 报“同版本内容不同”时还提示“先 unpin” | §10.5、M23 |

### 10.5 上架和下架：所有类型共同的缺口

每一张表的“上架”“下架”两行都是空的或者走不通。现有的只有这些：

- Repo 服务有完整的接口（§2.10），用上的只有 `store` 和 `list`。
- `app.publish` 能把 App、Agent 模板、扩展工具包放进本 Zone 的 Repo，但只有扩展工具的目录去读它；它拒绝 aiws 包，不认 skill 包。
- 没有签名，没有 BNS 发布，没有对别的 Zone 提供内容，没有按对象下载，没有下架命令，没有任何“这个 Zone 里有哪些包可以装”的界面。

按 Repo v2 的模型，完整的流程应该是这样，冻结时把它写进规范：

| 角色 | 流程 |
| --- | --- |
| 作者上架 | 打包，签 AppDoc，`store` 进自己 Zone 的 Repo（来源 `local`），`announce` 把 meta 发布到 BNS，之后别人来取时由 `serve` 提供内容 |
| 收录人收录 | `collect` 一份 meta，签发收录证明 |
| 用户获取并安装 | 解析 DID 或收到别人的分享，`collect`（带分享动作），只下载本地没有的内容，`pin`（带下载动作），安装，写安装动作 |
| 作者下架 | 撤销 DID 文档，`unpin`。已经装上的不受影响，升级检查显示“已撤销” |
| Zone 管理员下架 | `unpin` 或 `uncollect`，从本 Zone 的目录里拿掉；已经装上的不受影响 |

owner 定（Q16）：我初稿建议的“Zone 内货架”是站在收录者角度的，先不做；这一轮做自己的上架和下架，也就是上表第一行和第四行里不出 Zone 的部分（L2、U12）：

- 上架：把自己做的包存进本 Zone 的 Repo，来源是 `local`。
- 列出：Repo 能列出自己上架的全部 pikg。
- 下架：撤下来；已经装上的不受影响。

签 AppDoc 这一轮有了（G1）。`announce` 到 BNS、`serve` 给别的 Zone、收录、按对象下载，仍然只写流程，不实现。

### 10.6 M：由流程查出的遗漏

每条后面的括号是它出自哪张表。已经有任务编号的缺口不重复列。

**dapp**

| 编号 | 遗漏 | 做什么 |
| --- | --- | --- |
| M1 | 同一个版本号重新构建，会被当成升级装上去（打包） | 这和规则 4“同版本内容不同就拒绝”冲突。定为：正常安装拒绝并提示换版本号；本地开发安装允许，记录里标明是覆盖 |
| M2 | 升级时新版本多了必需权限，CLI 没法补授权（升级） | `app install`、`app upgrade` 在升级时接受安装参数；Desktop 的升级确认页显示新增的权限并让用户确认 |
| M3 | 装完以后改不了安装时的选项（管理） | 增加“重新配置”：同一个 AppDoc、新的参数，产生新的一代 spec，走同样的检查和确认。Desktop 详情页给入口 |
| M4 | 卸载删不干净（卸载） | 删除数据在应用所在的节点上执行；路径按 `BUCKYOS_ROOT` 算，不写死；默认数据目录和实例卷纳入清单；节点清理不再使用的镜像和包；重装时可用性按应用声明重新初始化 |
| M5 | 文档被撤销以后，已安装的应用没有任何处理（下架） | 定期复查已安装应用的文档状态，在应用卡片和升级检查里显示；要不要停掉留给主人决定，系统不自动停 |
| M6 | 应用没有地方声明数据迁移（升级） | 单实例脚本应用的受管 SQLite 使用 `rdb_upgrade`，其余数据由应用在启动时处理（§8 第 17 条） |
| M7 | 花园：Desktop 认不出真实安装的花园；卸载不撤授权（使用、卸载） | 认花园改用子类声明（N1）；花园应用卸载时提示并撤销它的授权 |

**agent**

| 编号 | 遗漏 | 做什么 |
| --- | --- | --- |
| M8 | Agent 包的 `agent.toml`、behaviors 在打包和登记时都不检查，坏的包要到 Agent 启动才发现（开发） | 登记时跑一遍 Loader 启动时的检查；`pikg doctor` 也跑 |
| M9 | `agent.toml` 整文件比对，本地改过就永远收不到模板的新设置（升级） | 按键合并，或者把 Agent 自己的改动放到单独的覆盖文件里。两种做法选一种 |
| M10 | Agent 创建以后，权限模式、是否跟随更新、角色补充都改不了，也不能换模板（管理） | `agent.update` 接受这几项；换模板等同于一次模板升级 |
| M11 | skill 的 lint 不在 `pikg build`、`pack` 里跑（打包） | 两处都跑，出错就不产出包 |
| M12 | 不能按包卸载 skill；自我改进的开关和恢复默认 UI 集合没有 CLI（卸载、管理） | 补齐 |

**aiws**

| 编号 | 遗漏 | 做什么 |
| --- | --- | --- |
| M13 | 控件升级用的迁移规则不随包走，要升级的人自己写（打包、升级） | 清单里加迁移规则，按“从哪个版本到哪个版本”组织；`ext.upgrade` 缺省用包里带的 |
| M14 | 系统自带的 aiws 包没有安装步骤：画报包靠 Agent 在 Topic 活动前比对版本，主人的 Agent 不跑 Topic 就拿不到；aiws 包不允许预装（安装） | 允许产品预装 aiws 包进每个用户的库，版本比较用规则 4 |
| M15 | 库里来了新版本，引入过旧版本的工作区没有任何提示，也不能一次全部升级（升级） | 打开工作区时比对各定义的来源版本和库里的版本，给出提示；提供“全部升级”，逐个试运行后一起提交 |
| M16 | HTML 控件的“信任”在 Desktop 上没有入口（管理） | 定义面板上加“信任这个控件”，要求 `manage` |
| M17 | 模板导出时的 `meta`、连带的数据、分类，Desktop 和 CLI 都设不了（开发） | “另存为模板”和 `template export` 补上这三项 |
| M18 | 已经建出来的工作区和画布不记录来自哪个模板、哪个版本（升级） | 建的时候记下包、模板、版本。升级语义定为不跟随，写进登记表；同一个 seed 再加一次时按记录下来的版本算 id |
| M19 | Desktop 自带的四个模板是客户端代码，不是库里的模板（使用） | 做成随系统预装的模板包（依赖 M14），或者在登记表里写明它们是内置的。两种选一种 |

**扩展工具**

| 编号 | 遗漏 | 做什么 |
| --- | --- | --- |
| M20 | 官方扩展包的新版本到不了已经装好的 Zone（上架） | 系统升级带来的种子比已装版本新时，在设置页提示可以升级，管理员确认后从种子安装；不自动换 |
| M21 | 节点按字母顺序装，不按依赖顺序（安装） | 按依赖排序 |
| M22 | “哪些 skill 用到这个包”读的是旧的文件布局，而且只读 control_panel 所在节点的盘（管理） | 改成问各个 Agent 的 `skills.list` |

**共同**

| 编号 | 遗漏 | 做什么 |
| --- | --- | --- |
| M23 | 所有类型都没有上架和下架（§10.5） | owner 定先做自己的上架和下架（Q16）：L2、U12。收录者一侧和跨 Zone 的部分以后做 |
| M24 | 文档与代码不符，梳理时碰到的：websdk `app.md` 写升级“健康才算成功、失败回滚”；skill 的 quickstart 和开发指南写可以经 `app publish` 和 DID 安装；aiworkspace README 的清单版本、宿主 API 版本落后；`format.md` 写两份扩展工具校验一致、写 `ext-tools check --full` 没说是哪个程序；多处注释还留着 skill 带 `tools/` 的旧说法 | 随对应的任务一起改，D 组收尾时逐条核对 |

## 11. 实施记录（2026-12-02）

### 11.1 做法与提交

- 动手前先写了所有落地方共用的 Rust 骨架：`AppType::AgentSkills`，`buckyos-api/src/pikg_trust.rs`（安全等级、内容类别、风险表、`decide_version` 规则 4、`PikgInstallRecord` 规则 3、`classify_signer`），`PikgInspection.signature`。再定了几份共同约定：`APPDOC.jwt` 的格式、`dir` 子包的放法、共用样例的位置、前门新增的 RPC、`useOpenPikgInstaller`。
- 然后 11 个包在同一工作树里并行：K1 Rust reader，K2 TypeScript reader，H 文档与标准，A1 前门，A2 部署与上架，B App Service 页面，C 安装对话框与打开方式，D skill，E 扩展工具，F Agent 模板，G aiws。包之间的接口变化由我转达，各包按转达再对齐一轮。最后 4 个翻译补了 Desktop 的 8 种语言。
- 提交：buckyos `b304afb1b`、websdk `d8b1426`（owner 已推送）。提交以后的收尾（本节写完时未提交）：
  - 安装对话框的 skill 确认页显示包的安全等级、签名人、版本变化和版本规则的拦截原因。
  - OpenDAN WebUI 新增的 5 条文案补齐 8 种语言。
  - D1、D2、V7 的文档核对：手册、App Service PRD、Sys Dlg、UI DataModel、AGENTS.md 的花园和画报两行、`doc/pikg/` 与代码逐项对照；`doc/sdk/app-dev-quickstart.md` 改成管理员的 sudo 会话、去掉 `--policy local-developer`。
  - 真实 Zone 验收时修的三处（§11.7.1）。
  - 去掉没人用的 `share.dialog.pikg.*` 文案键，修正 `InstallRecord` 注释里的 key。

### 11.2 T0 核对结果

| 编号 | 结果 |
| --- | --- |
| T0-1 | 两份 reader 都忽略不认识的 ZIP entry。`objects/`、`chunks/` 是保留目录，里面名字不合法的 entry 拒绝 |
| T0-2 | 现有的包（rootfs 预装、Jarvis、`paper`、测试样例）都没有 `APPDOC.jwt`，payload 都齐。缺 payload 的只有 `agent_mgr` 给每个 Agent 重打的内部包。`ext-core`、`ext-fonts` 的种子是 `.tar.gz`，不是 pikg |
| T0-3 | 第一轮时节点之间没有搬运 named store 内容的路径：非 OOD 节点读 `/ndm/proxy/v1` 得到 403，内核运行时的远端 store 构造是 `pub(crate)`。上架的包其实已经在 nfs-server 的 store 里（绑定 `packages` 桶时就要求）。第二轮补上了，见 §11.9 |
| T0-4 | `apps.inspect` 的真实返回与对话框 mock 逐字段对照，对照表在 A1 的报告里；对话框按真实形状重写了 `sysdlg/app_installer/wire.ts` |
| T0-5 | 改之前：Agent 模板的检查正常；aiws、ext_tools 被产品准入判成 UnsupportedTarget；`agent_skills` 在 Rust 侧解析失败。现在所有类型都能检查，产品准入只用于 `web` 和 `dapp` |
| T0-6 | `LOCAL_DEVELOPER` 下没有把调用者和包的 owner 绑定，只比对 `document.did == app_did` 和自称的 owner。现在只有管理员能装，风险收住 |
| T0-7 | 网关只按路径路由，`skills.*` 的鉴权在 opendan：owner 和 root 都能调，owner 名下的其他 App 也算（Q9）。现在装包还要求是管理员 |
| T0-8 | staging 的 FileObject 按内容寻址，写入时 chunk 已校验，不必每次整包重算；加了按 FileObject id 的 reader 缓存 |
| T0-9 | `ext-core` 单个平台约 690 MiB，五个平台约 6.8 GB；docker 应用几百 MB 到几 GB。staging 配额默认改成每个主体 8 GiB、每个 Zone 16 GiB |
| T0-10 | 两份 reader 的差异清单见 K1、K2 的报告。TypeScript 向 Rust 对齐了 `object_extensions`、保留命令 `xcall`/`site` 等；Rust 采用了 TypeScript 更严的 ZIP 结构检查、`objects/` 打开时校验、PACKAGE_META 字段白名单、tar 里的 `.` 和重名。没有采用的见 §11.6 |
| T0-11 | 改之前 aiws 包和 Agent 模板包要 `fetch --plan` 加 `--policy local-developer` 才能装；现在 `buckyos app install x.pikg` 直接走通 |
| T0-12 | app service 升级时节点上的顺序：旧容器继续跑，同时备好新镜像或新包；然后删旧容器、起新的。部署失败时旧容器还在跑，状态里显示新版本失败；启动失败时旧容器已经删了，服务中断。不自动回滚。写进了 `doc/app_service/rust_app_loader.md` §7.6 |
| T0-13 | 改之前 `objects/` 只在按需读取时校验，什么类型都收，没有生产者。现在打开时逐个校验 id；不在任何闭包里的作为附加对象保留，安装时收录证明（`cyinc`）和分享动作（`cyact`）写进 Repo |
| T0-14 | cyfs-ndn 不用改（PackageMeta 的 `content` 是不加校验的字符串）。named store 已有所需接口。staging 仍整包存成一个文件，`dir` 闭包在落地时拆进 named store。aiworkspace 自己的 chunk 代码不收超过 32 MiB 的文件 |
| T0-15 | Rust 和 TypeScript 都有现成的 Ed25519 签名和验签。CLI 能用 `~/.buckyos` 下的运维身份签，在节点上也能用该节点的设备身份签；keyref 身份、密码或 token 会话不行。owner 的密钥只在手机钱包里时 `pikg sign` 报 `IDENTITY_NOT_FOUND` |
| T0-16 | control_panel 按会话和用户记录判断；aiworkspace 加了 `Authenticator::is_admin`（读用户记录）；opendan 读 `users/<user>/settings` |
| T0-17 | 联系人在 msg_center 的 SQLite 里，只有 DID，没有公钥。“朋友”的公钥要靠解析 DID 得到（3 秒超时） |

### 11.3 按任务组

除下面注明的，各组任务都已实施。落点按包列在 §11.1 的分工里，细节在代码和 `doc/pikg/`。

- **F**：`format.md` 改成 v1 规范，新增 `types.md`、`drafts/data-source-package.md`、`drafts/asset-package.md`，画报标准在 `src/frame/aiworkspace/schemas/paper-template.md`。安装协议 §2.1–§2.4 和生命周期文档改了；golden fixture 换成 `doc/fixtures/appdoc-v1.jwt`。F6 的共用样例在 `test/app_installer_test/pikg_samples/vectors/`，31 个包（13 个应当接受、18 个应当拒绝），两份 reader 的测试读同一份 `vectors.json`。
- **S**：S1–S5 已做。S6 按 Q9 撤销。安装要求管理员加 sudo，统一走 control_panel 的 `require_install_admin(principal, sudo)`。
- **R**：R1 的浏览器 reader 在 websdk `src/pikg/`；R2 删掉了 OpenDAN WebUI 的手写解析；R3 aiworkspace 和 opendan 改用 `PikgReader`，删掉了 lib_opendan 的 reader；R4 保留 Python 打包，它打出的画报包纳入共用样例；R5 见 T0-10。
- **I**：I1–I12 已做。I7 由 control_panel 用调用者自己的 token 经 NFSP 读 Zone 文件，再存进 named store；没用 nfs_server 的路径对象 ID（那份 TODO 还没做）。
- **X**：
  - XE1–XE5 已做，XE6 没做（§11.6）。
  - XS1–XS5 已做。
  - XA1–XA6 已做。
  - XW1–XW6 已做。
- **U**：
  - U0–U10、U12 已做。U0 只做了一半：对话框的真实流程是一棵新的组件树，mock store 和原型对话框留给 mock e2e。
  - U10 只在 375px 宽度下检查过，没有在 iOS Safari、Android Chrome 真机上试。
  - U11 按 Q10 后做。
- **N**：
  - N1–N3、N7 已做。
  - N4、N5 只出了定义稿。
  - N6 下个版本。
- **P**：P1–P6 已做；`dir` 形式这一版只给 aiws。
- **L**：L1–L3 已做，L4 只立项。
- **G**：G1–G6 已做。
- **M**：
  - M1–M22、M24 已做。
  - M3 是“重新配置”，M18 是记下工作区来自哪个模板。
  - M19 选的是在登记表里写明 Desktop 的四个模板是内置的。
  - M23 由 L2、U12 承接。

### 11.4 接口：新增和变化的

- **签名**：`APPDOC.jwt` 的 header 是 `{"alg":"EdDSA","kid":"<签名人 DID>","jwk":{"kty":"OKP","crv":"Ed25519","x":…}}`，payload 就是 AppDoc。reader 用 header 里带的公钥离线验签；签名人是谁（自签、朋友、可信）由服务端判断。
- **`apps.staging.finalize`**
  - 输入可以给 `zone_path`；可以带 `source { kind, referrer?, curator?, note? }`。
  - 返回多了 `content_obj_id` 和 `source`。
- **`apps.inspect` / `apps.plan.recompute`** 多了：
  - `trust`、`landing { kind, installed, version_decision, version_rejection }`
  - `high_risk_params`、`standards[]`、`caller_is_admin`
  - `size { bytes, limit_bytes, exceeded }`、`blockers[]`、`contents`
  - 只有 Agent 模板有 `package_check`
  - 计划状态里多了 `upgrade_from`、`new_permissions`、`interrupts_service`
- **`apps.install.status`** 多了：`task_type`、`retry_of`、`commit_point`、`plan`、`plan_status`、`approval`、`trust`、`version_decision`、`result`。
- **升级、回退、重新配置**
  - `apps.upgrade { selector }` 只建一个 `app.update` 任务，等确认，只要管理员不要 sudo。
  - `apps.rollback`、`apps.reconfigure` 是两步：先出计划，再确认。
- **上架**：`apps.shelf.publish|list|unpublish`；`app.publish` 转给 `apps.shelf.publish`。
- **App 状态**：`apps.status` 等多了 `deployment`、`doc_state`、`previous_version`、`upgrade_interrupts_service`。
- **Agent 模板**
  - `agent.list_templates` 多了 `used_by`、`deletable`。
  - 新增 `agent.template.delete`、`agent.template.update_plan`、`agent.template.update`。
  - `agent.update` 能改权限模式、是否跟随更新、角色补充。
- **skill**
  - `skills.install_plan` / `skills.install` 接受 `{ pikg: { content_obj_id, pikg_digest } }`。
  - 返回多了 `identity`、`removes`、`pikg`、`landing`、`blockers`。
  - `skills.remove { app_id }` 按包卸载。
- **扩展工具**
  - `ext_tools.import { staging_handle, dry_run?, confirm_conflict? }`。
  - `ext_tools.plan` / `set_desired` 带 `app_id`、`replace`。
  - 新增 `ext_tools.skills`。
- **aiworkspace**
  - `ext.install`（installer 模式）收 `approved_by`、`source`。
  - 新增 `ext.library_entry`。
  - `ws.get_info` 多了 `from_template`。
  - 清单第 6 版的模板条目必须带 `category`。
- **嵌入的 Web App**：用 `AppFrameClient.openAppInstaller({ zone_path?, expect_kind?, agent_id? })` 拉起安装对话框。
- **CLI**
  - App：`pikg sign`、`pikg init --kind agent`；`app publish|published|unpublish|rollback|reconfigure`；`app install/upgrade --grant-new-permissions`。
  - skill：`skill uninstall <app_id>`、`skill ui-reset`、`skill self-improve`。
  - Agent：`agent set|templates|template-delete|template-update`。
  - 扩展工具：`ext-tools import --dry-run --confirm-conflict`、`ext-tools enable --app-id --rollback --replace`、`ext-tools skills`。
  - aiws：`aiws template export --category --meta`、`aiws ext-export --migrations`。

### 11.5 实施中替 owner 定的取舍（请过目）

1. **多了第五个安全等级 `stranger`**：签名验得过，但签名人既不是本 Zone 用户、也不是联系人、也不是可信发布者。§3.13 的表里没有这一档；风险按“无签名”那一列算。
2. **DID 必须连同公钥一起算数**：`kid` 是签名人自己写的，所以只认 DID 和公钥都对得上的。不知道公钥的联系人不算“朋友”；`SignerDirectory.trusted` 记的是（DID，公钥）对。
3. ~~内置发布者是抄来的一份名单~~：owner 12-02 定（§9.3 D2），改用 config_feed 的发布者信任表，见 §11.9。
4. **“可信签名”按证据判断**：签名人是 AppDoc 的 controller，并且这个 DID 在 3 秒内带权威证据解析到签名用的公钥。BNS 发布还没有，所以眼下实际只有内置发布者够得着。
5. **命令行的会话算 sudo**：它每次运行都要用密码或密钥重新登录，不会续期。
6. **同版本不同内容的覆盖要显式 `--policy local-developer`**，记录里标成 `dev_overwrite`；skill 包和 aiws 包不支持这种覆盖。
7. **按 DID 或目录安装的包**：解析证据是 Anchored 才算可信，否则算“无签名”，来源记为 `link`。
8. **标准检测器只报告、不拦截**：画报模板各 mode 的必需角色写在 `types.md` §9。
9. **`pikg sign` 的签名身份**：不加 `--out` 时直接改写原文件；允许用节点的设备身份签。
10. **上架列表**：任何管理员都能下架任何人上架的包；列表默认只列自己的。
11. **DID 文档状态**：从没发布过或已过期的 DID 文档显示为 `unknown`，不是 `revoked`。
12. **卸载 App**：`retain` 保留实例卷，`delete` 还删日志和 Agent 存储；卸载任务最多等 90 秒节点回报，没回报的节点记在 `removal_pending_nodes`。
13. **扩展工具**
    - 期望状态仍按清单 `id` 记，AppId 是字段，因为一个节点的 tools 目录每个 `id` 只能有一个包。
    - 没写 `app_id` 的种子默认是官方发布者；种子的安全等级记为 `system`、风险低。
    - 解析失败的期望记录保持不动、不卸载。
14. **Agent 模板**
    - “钉住版本”改由 control_panel 负责，Loader 总是同步它部署时的那个包。
    - `agent.toml` 按键合并：Agent 改过的键保留，其余跟随模板。owner 12-02 同意引入 `toml_edit`（§9.3 D5），合并后保留模板的注释，见 §11.9。
    - 删除模板要管理员加 sudo；内置模板不能删。
    - 四类变更摘要只在 Agent 的文件就在 control_panel 所在节点上时可用。
15. **skill**
    - 计划里有两种风险：`risk` 是手册文本里查出来的问题，`pikg.trust` 是 §3.13 的等级；记录存的是后者。
    - 同一个目录再装一次，也会移除它不再包含的 skill。
16. **aiws**
    - 库的数据库原地迁移，没有重建。
    - 从工作区存进库的条目不算低风险（S3）。
    - 用户删掉的预装包不会再回来，直到出了更新的版本。
    - 模板分类严格执行：整个工作区的模板只用于新建，画布和画报模板只用于加进已有工作区。
    - `dir` 子包里超过 32 MiB 的文件拒绝安装。
    - M18 的来源记录不随工作区导出。
    - `--install` 不经过包、直接存进库，所以 Agent 仍能把自己工作区的东西存进库。
17. **对话框**
    - 提交前关掉对话框，会释放这次 staging。
    - “打开应用”打开 App 自己的窗口，打不开时退回它在 App Service 的详情页。
    - 名字像密钥的环境变量会遮住。
    - App Service 页面上申请的一次 sudo，10 分钟内在本页复用。
18. **花园**：没带 `garden` 分类的旧花园，要装一个带分类的新版本才能授权。
    ~~Agent 不能再自己装包~~（owner 12-02 改了，§9.3 D1、§11.9）：原文是，这是“只有管理员能装”（Q3）带出来的：Agent 的会话既不是管理员的 Control Panel 会话，也不是 CLI 会话，装包一律被拒（`[install:session_not_allowed]`）。以前 Agent 自己装它做的花园和 App；现在要主人装，Agent 在装好以后授权。手册（`garden_build`、`buckyos_app_dev`、`buckyos_dev_release`、`opendan_agent_dev`）已经按这个写。要不要给 Agent 开一条路，请 owner 定。
19. **翻译**：几处措辞请看。
    - 俄语“画报”用了 журнал，它也是“日志”的意思。
    - 德语的“角色补充”和 Add Agent 向导里的词不一致。
    - 繁体中文里新文案用 套件、應用程式，旧文案是 應用包、應用；同一个安装页上既有 模板 也有 範本。
    - 阿拉伯语的 نشر 同时表示“部署”和“上架”。

### 11.6 没做的与已知缺口

- ~~XE6~~（12-02 已做，§11.9）。原文：节点之间不搬运 Repo 里的内容，多节点 Zone 上不持有 Repo 的节点装不了 Repo 里的扩展工具，现在只能靠随系统发布的种子（手册已写明）。要补三样：给节点读对象的权限（`p, node, obj://ndm/objects, read` 或按节点授权 `bucket.grant_holdings`）；repo_service 和 nfs-server 放在同一节点，或者写入走 NDM；内核运行时可用的远端 named store 构造，再让 node_daemon 把包拷进本机。第一样是权限改动，要 owner 定。
- ~~只读 Agent 装不了 skill 包~~（12-02 已解决，§11.9）。原文：它的运行身份读不到 `users/<user>/settings`，判断不了调用者是不是管理员。要么 control_panel 加一个查管理员的 RPC，要么改 RBAC 规则。管理员替别人的 Agent 装 skill 包，这一版也做不到（§9.2 第 1 条）。
- **没有采用的严格检查**：PackageMeta 的 owner/author 必须等于 AppDoc 的。采用的话，`agent_mgr` 给每个 Agent 重打的包会被拒：那些包把 AppDoc 的 owner 设成 Zone DID，PackageMeta 的 owner 却沿用模板的。环境前缀、selector 冲突、docker digest 格式这几条规则在 `app_doc.rs` 里，没有动。
- **没有界面的**：staging 配额（只有 system-config 键 `services/control_panel/settings/pikg_staging`）、按包卸载 skill（只有 CLI 和 RPC）。
- **M4 剩的**：网关节点上静态 web 的目录卸载时不删；包目录删了以后索引条目还在，重装不受影响。
- **多节点下没验证的**：skill 包的 staging 对象在别的节点上能不能读到。
- **U11（BuckyOSApp 打开 `.pikg`）**：按 Q10 后做。
- **公开链接的 `options`**（目标、安装参数、离线）在对话框的真实流程里被校验后丢掉了，没有带进检查。
- **CLI 的用户登录**：`buckyos` 的密码和密钥登录都以 `app:buckycli@<user>` 为目标，用户名下没有这个 App 时 verify-hub 拒绝（`AppAccessDenied`）。本机 Zone 就是这样，是这次之前就有的问题，没有修。
- **L4、N4、N5、N6**：按 §4 只立项或只出定义稿。

### 11.7 验证

- **Rust**
  - buckyos-api、control_panel、scheduler、repo_service、node_daemon：1154 过，0 失败，10 忽略。
  - opendan 全量（lib 119、loader 35 等）全过。
  - libopendan 的 skill 回归 4 组全过。
  - aiworkspace 各 crate：ext 13/13；`apply_log` 的 digest 和 `session.rs` 的旧库用例失败，和这次改动无关，没核对基线。
  - `cargo check --workspace --all-targets` 无错误。
- **共用样例**：31 个包两份 reader 结果一致，浏览器的构建产物也一致。
- **websdk**：CLI 214/214；`src/` 的 tsc 干净。
- **Desktop**
  - tsc 干净，eslint 0 错误。
  - AI 工作区扩展和选择器 e2e 17/17。
  - 各包各自跑过：安装对话框（真实流程 10/10，原型 34/34）、App Service 管理、扩展工具设置、Agent 模板、花园。
  - 合并跑一遍：安装对话框（原型、真实流程、打开方式、取消）、App Service 全部页面、扩展工具设置、Add Agent 向导、Users & Agents、文件管理器、Preview、分享、系统选择器、花园，21 个 spec 共 211 条，210 过。失败的 1 条是 `users-agents.spec.ts:95`（手机上的实体搜索层），F 包核对过：去掉这次的改动也失败。
- **OpenDAN WebUI**：Skills 页 e2e 9 过、1 跳过（拉起对话框那条要链上新的 websdk）。
- **没跑的**
  - 真实模型回放 `goal_replay`（画报那条已改成“预装、Agent 不装”）。
  - 真实 Zone 的验收见下面 §11.7.1。

#### 11.7.1 真实 Zone 验收（2026-12-02，本机 Zone `test.buckyos.io`）

部署方式：`uv run buckyos-build.py`、`./build_aios --local-test`、`uv run start.py`。登录方式和 Desktop 一样：verify-hub `login_by_password` 拿 Control Panel 会话，`sudo_by_password` 拿 sudo 会话，包经 NDM 上传后 `apps.staging.finalize { source_obj_id }`。CLI 自己的用户登录在这个 Zone 上被拒（`AppAccessDenied`：用户名下没有 `buckycli` 这个 App），是既有问题，所以 CLI 这条入口没有在真实 Zone 上走。用的包是共用样例（§11.3）和现场打的 `vweb` 0.1.0（内容不同）、0.2.0。

| 验收 | 结果 |
| --- | --- |
| V1 web | 带签名的样例：检查显示签名人 `did:bns:pikg-test-signer`、安全等级 `stranger`、风险中；没有 sudo 的提交被拒（`[install:sudo_required]`）；带 sudo 提交，任务成功，`approved_by` 是 devtest，Repo 里有安装动作；状态里配置已发布、已部署、健康三项都对。升级到 0.2.0：检查得到 `UPGRADE` 计划和 `upgrade_from`，任务成功，上一个版本 0.1.0 保留，`available_actions` 有 `rollback`。`apps.rollback` 两步回到 0.1.0，运行的是 0.1.0 的 AppDoc。卸载（`delete`）成功 |
| V1 aiws | 控件包装进 devtest 的库，结果里有规则 3 的记录和 Repo 安装动作；同一个包再检查是 `satisfied` |
| V1 Agent 模板 | 检查里跑了 Loader 的检查（`package_check.ok`）；无签名的模板风险为高；登记后 `agent.list_templates` 列出、可删；删除成功；内置的 Jarvis 删除被拒（`template_bundled`） |
| V1 skill 包 | jarvis 的服务自己从 named store 读 staging 的包，计划带 §3.13 的等级和 `landing`；安装、列出、按 AppId 卸载（`skills.remove { app_id }`）都成功 |
| V1 扩展工具 | `ext_tools.import` 先预览、再导入；启用后节点 ood1 装成 active，安装回执里有 `app_doc_object_id`；停用后节点上的文件移除 |
| 上架 | `apps.shelf.publish`、`list { mine }`、`unpublish` 都成功，列表里有类型、版本、大小、上架人 |
| V3 | 临时建了一个普通用户：能检查包，看到等级，`caller_is_admin: false`、阻塞原因 `admin_required`；提交被拒（`[install:admin_required]`），带 sudo 也一样。验完删了这个用户 |
| V4 | 同版本不同内容：检查得到 `same_version_different_content`，提交被拒（`CONFLICT`）。降级：检查得到 `downgrade`，提交被拒（`DOWNGRADE_NOT_ALLOWED`）。指纹不一致在单测里覆盖，真实 Zone 上没有单独测 |

验收中查出并修掉的：

- **已装 App 的新版本包被当成新装**：`apps.inspect` 不带 `action` 时，对已经装上的 App 出的是 `FRESH_INSTALL` 计划，提交报 `PLAN_NOT_APPLICABLE`。CLI 会自己再检查一次所以没事，Desktop 对话框会失败。改成服务端发现 App 已安装就按升级出计划（`app_installer.rs` `handle_apps_inspect`）。
- **skill 记录的确认人**：写的是会话所属的 App（`app:control-panel@devtest`），改成人（`devtest`）。
- **staging 桶的配额**：`pikg_staging` 桶声明的是 2 GiB，和 staging 设置默认的每个 Zone 16 GiB 不一致，大的包（官方扩展工具整包约 6.8 GB）会被桶卡住。改成 16 GiB。

没做的：

- 浏览器里的 Desktop 对话框没在真实 Zone 上走一遍（要给网关配测试用的 TLS 和解析规则），对话框的真实流程只有对着模拟后端的 e2e。
- V2（手机浏览器、从 Zone 选包时字节不经过手机）没做。
- V5 已在两份 reader 上验过；V6 在 Desktop 代码里搜过，没有“请用 CLI”的提示了；V7 由文档核对做过（§11.1）。

### 11.8 node_updater 每周 review 要看的格式变化

- **安装记录**：`InstallRecord` 多了 `pikg_obj_id`、`pikg`、`previous`。
- **其他记录的新字段**：`AgentTemplateRecord` 多了 `pikg`，staging 元数据多了 `content_obj_id`、`source`。
- **aiworkspace 库**：`library_packages` 升到 v2（`origin`、`app_doc_object_id`、`record_json`，去掉 `mode`），新增 `library_seeded` 表。
- **扩展工具**：节点上 `tools/installs/*.json` 多了 `app_doc_object_id`；期望记录、目录条目多了字段；种子清单可以写 `app_id`。
- **其他**：节点配置里 App 实例多了 `removal`；skill 记录里多了 `install.pikg`。

### 11.9 第二轮（2026-12-02，按 §9.3 的裁决）

做法同第一轮：共同约定（规则 A、规则 B）写在会话的 ROUND2-BRIEF 里，6 个包并行，加 1 个包做 owner 选的“Agent 装无签名包按外部来源算”。

**规则 A：谁能改变已安装的包**（装、升级、回退、重新配置、卸载、上架下架、扩展工具的导入启用、Agent 模板、aiws 库、skill 包）

| 谁 | 条件 |
| --- | --- |
| 管理员的 Control Panel 会话 | 要 sudo（密码） |
| 管理员的 CLI 会话 | 算 sudo |
| 管理员的读写 Agent（代表主人） | 包的风险不是“高”就不要密码；“高”的拒绝（`[install:password_required]`），由主人在安装对话框或命令行输密码确认。手头没有包的动作（卸载、回退、下架、删模板、停用扩展工具）按安装时记下的风险算，没有记录按“高”。删除 App 数据的卸载一律要密码 |
| 只读 Agent | 不能装也不能卸；主人或主人的其他读写 Agent 给它装 |
| 其他 | 拒绝 |

- **Agent 装无签名包按外部来源算**（owner 12-02 选的）：Agent 自己声明的来源不可信，所以 Agent 装无签名或陌生签名的包时，按“消息或链接来的”算风险，里面有代码就要主人的密码。本 Zone 的 Agent 签的包算“自签”：Agent 先 `buckyos pikg sign` 再装自己做的包（花园、App、skill 包）。签名由控制面板用这个 Agent 的密钥代签，私钥不进容器。
- **记录**：`approved_by` 是主人；Agent 做的另记 `acting_agent`（Agent 的 DID）。
- **`apps.inspect` 多了 `actor`**：`{ kind: admin | cli | agent | none, needs_password, owner_user_id, acting_agent? }`；Agent 检查高风险包时 `blockers` 里有 `password_required`。
- **CLI**：Agent 遇到 `[install:password_required]` 得到 `PASSWORD_REQUIRED`（退出码 4）和交给主人的提示。
- **skill 包装到只读 Agent 上**：管理员判断改走 control_panel 的 `user.list`（只读运行身份也能调，控制面板用自己的身份回答），不再读 `users/<user>/settings`。

**规则 B：可信发布者**

- 用 config_feed 的发布者信任表（`system/publisher_trust`，默认值随二进制，管理员在 设置 › 配置订阅 里改）。签名人的 DID 在表里、公钥是它的公钥之一、对领域 `pikg`（没有就看 `*`）的信用大于 0，才是“可信签名”；小于 0 表示明确不可信。去掉了抄的内置名单。
- “AppDoc 的 controller 有权威解析证据”这条路保留。
- `PikgTrust.trusted_by` 说明为什么可信（哪条表项或解析证据），安装对话框显示。

**其他**

- **`agent.toml` 合并**用 `toml_edit`，保留模板的布局和注释；合并结果解析后必须和按键合并的结果一致，否则退回旧写法。
- **XE6 多节点分发**：节点缺包时调 `repo.serve`，repo_service 核对权限后用 `bucket.grant_holdings` 只把这一个包的对象和 chunk 授给这个节点，node_daemon 经本机网关的 `/ndm/proxy/v1` 拷进本机 named store（可断点续拷、逐块校验），用完解除 pin。新增的权限只有一条：`p, node, obj://bucket/zone/repo-service/_/packages/*, ^read$, allow`，只有 `serve` 会检查它。

**这一轮替 owner 定的（请过目）**

1. 一个包的 Agent 风险判断以服务端为准：检查时就算出 `actor.needs_password`，提交时再算一次。
2. 规划类的步骤（回退和重新配置的计划、单个 App 的 `apps.upgrade`、`ext_tools.import --dry-run`、上架列表）对 Agent 不论风险都开放，只有提交受规则 A 限制。
3. 人从自己的 aiws 库里删条目不要 sudo（Desktop 的“移除”按钮照旧）。
4. 发布者信任表里 `pikg` 的信用小于 0 时，controller 解析证据那条路也不算可信；等于 0 时不算可信也不拒绝。读不到 Zone 的信任表时按空表算（不回退到默认值），没有这个 key 才用默认值。
5. XE6：
   - 授权不限于扩展工具，任何上架的包都能这样分发（以后多节点装 App 用得上）；只放扩展工具是 `serve` 里一行判断。
   - 节点拷的是整个包（所有平台，ext-core 有几 GB），非 nfs-server 节点上的副本解除 pin 后实际上不会被回收。
6. skill 计划里的两种风险并存：`risk` 是手册文本里查出的问题，`pikg.trust` 是 §3.13 的等级，规则 A 用后者。

**没验证的**：多节点分发没在真实多节点 Zone 上跑；Agent 在真实 Zone 上装包见 §11.9.1（如果做了）。
