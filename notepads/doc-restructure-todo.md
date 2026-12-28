# BuckyOS 文档重构 TODO

2026-12-03，按 owner 的思路整理；同日 owner 分两轮写回了全部问题的答复，已并入正文，原话记录在第 7 节。盘点基线：buckyos `4be1f9ad6` 加当时的工作区改动（这些改动随后已提交，HEAD 为 `8950929e2`），同级的 cyfs-gateway、cyfs-ndn、buckyos-websdk、buckyos-base 取当天工作区。第 2 节的数字是盘点时量的，执行时脚本按实际清单处理。

本文只立项，未动任何文件。没有待定的问题，可以从 T0 开始执行。

## 1. 目标

- 根目录 `README.md` 是总入口，能跳到其他语言的 README，并把第三方开发者引到两个文档目录：`doc/`（BuckyOS 的架构设计）和 `sdk/`（面向第三方开发者）。两个目录并列放在仓库根目录。
- 两个目录的结构相同：英文文档直接放在目录下，中文在 `zh_CN/`，以后的语言按同一规则加目录。第一批语言：中文、英文、法语。
- 中文是原文，由 owner 先写；其他语言由翻译任务生成。
- 顺序：
  1. 把测试和构建读取的文件从 `doc/` 挪走（owner：测试依赖 `doc/` 不合适）；
  2. 现有 `doc/` 整体改名为 `design/`，继续作为内部设计文档的目录；
  3. 按第 5 节的大纲选题，把合适的文档提取到 `doc/` 和 `sdk/`；
  4. 整体 Review 选题，对照现有实现把选入的文章写完善。

## 2. 现状

| 项目 | 数字 | 说明 |
| --- | --- | --- |
| `doc/` 的文件 | 938 个，426 个目录 | `.md` 425 篇，其余主要是测试夹具和 schema |
| `.md` 的语言 | 中文 386 篇，英文 13 篇（去掉夹具后的 399 篇） | 没有成对的中英文版本，`README_zhCN.md` 除外 |
| 仓库内其他位置对 `doc/` 路径的引用 | 351 个文件、575 行 | Rust 154 个文件、TS 63、md 63；绝大多数是注释里的“见 `doc/…` §x”，真正读文件的见 2.1 |
| `notepads/`、`product/`、`proposals/` 对 `doc/` 的引用 | 860 行 | 历史记录，不改 |
| `doc/` 内部的相对链接 | 2491 个，其中 984 个指向 `doc/` 之外（`../../src/…` 等，分布在 120 篇里） | 决定了 `design/` 放在哪一层最省事，见 4.2 |
| 其他仓库对本仓库 `doc/` 的引用 | buckyos-websdk 17 处、cyfs-gateway 4 处、cyfs-ndn 2 处 | 多数是 `github.com/buckyos/buckyos/blob/main/doc/…` 形式的链接 |

### 2.1 读取 `doc/` 的测试与构建

下面是全部会打开 `doc/` 下文件的代码，按被读的东西分组。“建议挪到”一栏是 T0 的内容。

**A. 放在 `doc/` 下的测试数据**

| 现在的位置 | 文件数 | 读它的代码 | 建议挪到 |
| --- | --- | --- | --- |
| `doc/fixtures/appdoc-v1.*` | 6 | `src/kernel/buckyos-api/src/app_doc.rs`（7 处 `include_str!`）、`content_handler.rs`（1 处） | `src/kernel/buckyos-api/testdata/`（目录已有）。websdk 的 `cli/fixtures/` 里有内容相同的一份，两边照旧各自保存 |
| `doc/opendan/protocol/fixtures/` | 454 | `lib_opendan`：`tests/fixtures.rs`、生成器 `examples/fixtures.rs`、`examples/support/fixture_paths.rs`；`homestation`：`src/garden.rs` 的测试、`tests/garden.rs`、`tests/site_feed_vectors.rs`；`src/tools/buckyos-agent`：`lib/reflow_test.ts`、`lib/site/feed_test.ts`、`lib/site/testing.ts`；Desktop：`tests/e2e/fixtures/agentBrowserSite.ts`、`tests/e2e/pages/agent-browser.urls.spec.ts` | `test/opendan/fixtures/`。四个模块共用，放仓库级的 `test/` 下 |
| `doc/opendan/protocol/schema/` | 39 | 没有测试读它。由 `xagent schema <dir>` 和夹具生成器导出，生成器固定写到夹具目录旁边的 `schema/` | 跟着夹具走：`test/opendan/schema/` |
| `doc/workspace/hello-controls/`、`doc/workspace/control-examples/` | 15、16 | `src/frame/aiworkspace/server/tests/ext.rs`；Desktop：`tests/aiworkspace/extensions.spec.ts`、`tests/aiworkspace/fixtures.ts`、`tests/dv/aiworkspace.controls.spec.ts`、`tests/dv/aiworkspace.extensions.spec.ts` | `src/frame/aiworkspace/examples/`。它们是给第三方看的示例控件，各自的 README 是教程，S06 取材后链接到这里 |
| `doc/ai-canvas/e2e/runs/` | 不入库（`.gitignore`） | `test/canvas_e2e/cases.mjs` 从这里读一次运行留下的证据 | `test/canvas_e2e/runs/` |

夹具目录有一个路径长度的约束：`fixture_paths.rs` 为了 Windows checkout，按仓库内前缀 `doc/opendan/protocol/fixtures/`（30 个字符）计算每个文件的路径预算，`tests/fixtures.rs` 断言整条路径不超过 210。新位置的前缀不超过 30 个字符，现有夹具就不用重新生成；`test/opendan/fixtures/` 是 22 个字符。放到 `src/frame/lib_opendan/` 下面会超出，需要重新生成整套夹具。

**B. 被测试读取并校验内容的文档**

| 文档 | 读它的代码 | 做什么 | 建议挪到 |
| --- | --- | --- | --- |
| `doc/aicc/protocol_clients.md` | `src/frame/aicc/src/protocol/client_catalog_tests.rs`、`protocol_server/catalog_tests.rs` | 文档里两段生成区必须和注册表一致；`AICC_UPDATE_CLIENT_CATALOG_DOC=1` 时测试重写这两段 | `src/frame/aicc/`（crate 根目录） |
| `doc/aicc/provider_operation_bindings.md` | `src/frame/aicc/src/call/mod.rs` 的测试、`provider/builtin/wire_snapshot_tests.rs`（`include_str!`） | 生成区必须和内置 Provider 的绑定一致；`AICC_UPDATE_BINDINGS_DOC=1` 时重写 | 同上 |
| `doc/aicc/aicc_e2e_test_requirements.md` | `test/aicc_test/acceptance/acceptance.test.ts`、`preflight.ts` | 从文档里解析 api_type 与 method 的对应表，和用例清单核对 | `test/aicc_test/acceptance/` |

这三篇挪走以后，`.github/workflows/dev-tests.yml` 里的 `doc/aicc/**` 触发条件可以删掉，`src/**` 和 `test/aicc_test/**` 已经覆盖。

**C. 构建读取的文档**

| 文档 | 读它的代码 | 建议 |
| --- | --- | --- |
| `doc/licensing.md` | `src/tools/prepare_licenses.py` 把它作为 `SOURCE.md` 放进发行包；`src/tools/tests/` 下 3 个测试；43 份 `NOTICE` 写着 `See doc/licensing.md` | 留在 `doc/licensing.md`。它本身就是随包分发的文档，不是测试数据；路径不变，以上各处都不用改。按新规则出英文版，中文放 `doc/zh_CN/licensing.md` |

**D. 界面和 Agent 手册里指向文档的链接**（不是测试，T1 里直接改成新路径）

- 激活页：`src/kernel/node_active/src/components/domain/DnsApiPanel.tsx` 的 `PROVIDER_GUIDE_URL` 拼出 `…/doc/user/dns-providers/<服务商 id>.md`；`res/dns_providers/*.json`（9 种语言）的文案里写着 `doc/user/dns-providers/route53.md`、`alidns.md`。
- Jarvis 的 skill：`cmd_skills/buckyos_app_dev`、`buckyos_dev_release` 的参考资料里有 7 个 `blob/main/doc/…` 地址（`pikg/format.md`、`pikg/types.md`、`pikg/README.md`、`sdk/app-package-config.md`、`sdk/app-dev-quickstart.md`、`sdk/OpenDAN_Agent_Dev_Guide.md`、`arch/agent_daemon.md`）。

除了以上各项，代码里其余出现 `doc/…` 的地方都是注释、报错文案或示例字符串，不读文件。

## 3. 目标结构与规则

### 3.1 目录

```
README.md              英文，总入口；顶部是语言切换
README_zhCN.md         中文（已有，文件名不变）
README_fr.md           法语（新增）
doc/                   BuckyOS 的架构设计
  README.md            目录页（英文）
  <article>.md         英文文章
  licensing.md
  images/              图片，各语言共用
  zh_CN/               中文原文：README.md 和同名文章
  fr/                  法语
sdk/                   面向第三方开发者
  README.md
  <article>.md
  enterprise/          企业版与运维类文档
    dns-providers/
  images/
  zh_CN/               镜像上面的结构，含 enterprise/
  fr/
design/                内部设计文档：重构前的 doc/ 原样改名，以后的模块设计文档也写在这里
  archive/             不再维护的旧文件
notepads/              实现阶段的讨论（已有，不动）
```

### 3.2 规则

1. **语言目录。** 目录名是 locale 代码：`zh_CN`、`fr`。没有地区变体的语言只写语言码。新增一种语言就是新增一个目录加一份 `README_<lang>.md`，不需要改别的东西。
2. **默认语言不设目录。** 英文文档直接放在 `doc/`、`sdk/` 下，不放进 `en/`。可以有主题子目录，目前只有 `sdk/enterprise/`；语言目录镜像同样的结构，`sdk/enterprise/deploy.md` 对应 `sdk/zh_CN/enterprise/deploy.md`。
3. **文件名。** 同一篇文章在各语言目录里路径相同，用小写英文加连字符。文件名带主题前缀（`kernel-`、`flow-`、`xllm-`、`app-`），按字母序能自然分组；不用数字前缀，免得调整顺序时改一串链接。阅读顺序由目录页决定。
4. **原文与译文。** `zh_CN/` 是原文，英文和其他语言都是译文。内容的修改只进中文稿，译文由翻译任务重新生成；直接改译文的内容会在下一次翻译时丢失。
5. **互相引用。** 文章之间用相对链接，只指向同一语言的文章（`doc/` 与 `sdk/` 之间也是）。指向代码用仓库内路径。
6. **引用内部设计文档。** 正文不链接 `design/`。确实需要给出内部设计文档时，统一放在文末“深入阅读”一节，并注明是中文的内部设计文档、以代码为准。
7. **图片。** 放在 `images/`，各语言共用同一张图；图里尽量不放整句文字，必须有文字的图按语言加后缀（`boot-flow.zh_CN.svg`）。
8. **译文尚未生成时。** 英文目录页照常列出全部文章，没译好的那一行链接到中文稿并标 `Chinese only`。不放空的占位文件。
9. **翻译任务的记录。** 每篇译文开头用一行 HTML 注释记下来源文件和来源的 git blob 哈希。检查脚本比对哈希，列出过期的译文。这是翻译任务唯一需要的记录，不进 CI 门禁。
10. **术语表。** `doc/zh_CN/glossary.md`，中英法三列，覆盖 Zone、OOD、ZoneGateway、许愿格、Thunk 等词。翻译任务以它为准，读者也能直接查。

### 3.3 三类文档的分工

owner 定的逻辑：`doc/`、`sdk/` 放的都是定稿的设计，和现在的实现对得上，或者包含一些规划；不会有落后于实现的设计。实现阶段的讨论放在 `notepads/`。

| 位置 | 放什么 | 和实现的关系 | 语言 |
| --- | --- | --- | --- |
| `doc/`、`sdk/` | 定稿的设计，给贡献者和第三方开发者读 | 与当前实现一致，或领先于实现；不允许落后 | 中文原文加译文 |
| `design/` | 模块级的内部设计文档：需求、方案、协议细节、数据 schema | 可能滞后，以代码为准 | 中文，不翻译 |
| `notepads/` | 实现阶段的讨论：TODO、review、实施记录 | 过程记录，不代表现状 | 中文 |

“不落后于实现”要靠两条约定来保证，都写进 `AGENTS.md`（T1.4）：

1. **规划的内容要标出来。** 文章里尚未实现或只实现了一部分的内容，用统一的写法标明是规划，不和已实现的混写。
2. **改实现的同一个变更里改文章。** 每篇文章末尾有一节“对应实现”，列出它描述的源码路径。修改用户可见的行为、接口、配置、路径时，在 `doc/zh_CN/`、`sdk/zh_CN/` 里搜这些路径，找到受影响的文章，在同一个变更里更新中文稿；译文由 3.2 第 9 条的检查脚本标为过期后重新生成。做法和 `AGENTS.md` 里 cmd_skills 的联动维护相同。

## 4. 现有文档改到 `design/`

### 4.1 范围

- 改名为 `design/`：`doc/` 整棵树（T0 挪走的和 `licensing.md` 除外）。
- 进 `design/archive/`：根目录的 `buckyos介绍.md`、`Project templates.md`、`no_useAGENTS.md`。它们不再维护，`design/` 里其他文档还在用，所以单独放。
- 留在根目录：`Contributor Guide.md`、`DAO Rules.md`。
- 不动：`product/`、`proposals/`、`notepads/`、`harness/`。

### 4.2 做法

**`design/` 放在根目录，和 `doc/` 同级。** 这样是一次纯改名 `git mv doc design`：目录深度不变，`doc/` 内部的 2491 个相对链接（包括指向 `src/`、`product/` 的 984 个）全部继续有效。如果放在 `doc/` 下面的子目录里，所有文件深一层，那 984 个链接要逐个多加一级 `../`。

1. **先做 T0**：把 2.1 的 A、B 两组挪到代码和测试目录，改掉读取路径，跑通测试。做完以后没有测试读 `doc/`，后面的改名不会让任何测试失败。
2. **选一个安静的时间点改名。** 改名会和所有正在改 `doc/` 的工作冲突。先把涉及 `doc/` 的未提交改动和在途 PR 合入或暂存；12-03 晚 `8950929e2` 时工作区是干净的。
3. **改名单独一个提交**，只改名，不改内容。这样 `git log --follow` 和合并时的改名识别都能正常工作。
4. **改引用单独一个提交**，用脚本做前缀替换，范围见 4.3。
5. **已经发出去的旧路径不做兼容**（owner：breaking change，直接调整）。激活页的地址和文案、Jarvis skill 里的地址直接改成新位置；已发布版本里的旧链接会失效。
6. **写 `design/README.md`**：这里是内部设计文档，可能滞后，以代码为准；不翻译；定稿的设计在 `doc/` 和 `sdk/`，实现阶段的讨论在 `notepads/`；旧记录里的 `doc/x` 现在是 `design/x`。

提取文章时，`design/` 里的原文默认不动：新文章是面向读者重写的一份。原文被新文章完全取代时删除原文，并同时改掉对它的引用，避免同一件事有两份说法。

### 4.3 要跟着改的引用

| 位置 | 数量 | 处理 |
| --- | --- | --- |
| `src/`、`test/`、`publish/` 里的注释和文案 | 339 个文件 | 脚本把 `doc/<一级名字>` 替换为 `design/<一级名字>`。一级名字取改名前 `doc/` 下的实际清单，这样 `publish/exttool/ext-core/smoke/page-render.sh` 里临时目录的 `doc/a.png` 之类不会被误改 |
| 示例字符串 | 3 个文件 | `desktop/src/components/conversation/mock/worksessions.ts` 与对应的 e2e 断言、`lib_opendan/tests/work_card.rs` 里有碰巧形如 `doc/llm_context/…` 的示例文本，脚本排除这几个文件 |
| `AGENTS.md` 的目录地图和正文、`harness/SKILLS/` 的 3 个 skill | 4 个文件 | 手工改：按 3.3 写清三类文档的分工和联动维护的约定 |
| `.github/workflows/dev-tests.yml`、`.gitignore` | 3 处 | T0 里处理：删 `doc/aicc/**`，`/doc/ai-canvas/e2e/runs/` 改成 `test/canvas_e2e/runs/`；`doc/local` 按实际用途处理 |
| 根目录 README 两份 | 各 9 处链接 | 随 T2 的 README 改写一起做 |
| 激活页、Jarvis skill | 2.1 的 D 组 | 先由上面的脚本指到 `design/`；新位置就绪后改成 `sdk/enterprise/dns-providers/` 和文章的新路径（T2.3） |
| `notepads/`、`product/`、`proposals/` | 860 行 | 不改 |
| buckyos-websdk、cyfs-gateway、cyfs-ndn | 23 处 | 各仓库单独提交；websdk 的 README 和模块文档要先于下一次 npm 发布改完 |

### 4.4 验收

- T0 完成后：在 `src/` 下 `cargo test -p buckyos-api -p aicc -p libopendan -p homestation -p aiworkspace -- --test-threads=1` 通过；`src/tools/buckyos-agent` 的 `deno test -A lib/` 通过；`test/aicc_test/acceptance` 的 preflight 通过；Desktop 的 aiworkspace 扩展用例和 agent-browser 的 URL 用例能找到夹具。
- T0 完成后：`git grep` 在 `.rs`、`.ts`、`.tsx`、`.mjs`、`.py` 里找不到打开 `doc/` 下文件的代码，`prepare_licenses.py` 读 `doc/licensing.md` 除外。
- 改名后：`design/` 内部的相对链接解析结果和改名前一致；仓库里（除 `notepads/`、`product/`、`proposals/`）不再有指向旧 `doc/<一级名字>` 的引用。

## 5. 选题表

表里的素材路径相对于 `design/`（即现在的 `doc/`）；带仓库名的在别的仓库；括号里是素材最后一次修改的日期。

方式一栏的含义：

- **改写**：有一篇主素材，按现有实现校对后改写成面向读者的文章。
- **合并**：多篇素材合成一篇。
- **新写**：没有成型的素材。
- **摘要**：主文档在别的仓库，这里只写概要并链接过去。

大纲是参考方向，拆分由执行的人结合实现和篇幅决定（owner 对 Q6 的答复）。下表是起点，写作中发现一篇过短就并入相邻的文章，过长就拆开，T4.1 统一过一遍。

### 5.1 `doc/`：BuckyOS 的架构设计

**概述**

| 编号 | 大纲节点 | 文件 | 素材 | 方式 | 备注 |
| --- | --- | --- | --- | --- | --- |
| D01 | 概述（入口） | `overview.md` | `arch/README.md`、`arch/01_overview.md`（07-18）、根目录 `buckyos介绍.md` | 合并 | `01_overview.md` 里还有 `new_doc/ref/…` 这样的失效路径，说明它经历过一次没做完的重构 |
| D02 | 分层设计 | `architecture-layers.md` | `arch/01_overview.md`、`arch/BuckyOS Architecture.drawio`、`arch/BuckyOS 架构设计原则.md` | 合并 | 四层各一节；内核各组件只写定位，细节链到 D05–D08 |
| D03 | 协议层：自由互联网 | `protocol-open-internet.md` | `arch/认识BNS.md`、`arch/BNS 去中心的名字系统.md`、buckyos-base `doc/bns.md`、cyfs-gateway `doc/BNS/` | 合并 | 和 D12 的分工：这里讲协议怎么做，D12 讲为什么要做 |
| D04 | 协议层：(Agent) Content Network | `protocol-content-network.md` | cyfs-ndn `doc/CYFS Protocol/Content Network.md`、`可计算的 Content Network.md`；`opendan/protocol/Personal Site Protocol.md`、`homestation/` | 合并 | 讲内容怎么发布、收录、消费和确权，Agent 是其中的发布者和消费者 |
| D05 | 内核：system config | `kernel-system-config.md` | `arch/03_system_config.md`（06-22）、`arch/system_config_reference.md`（11-23） | 改写 | |
| D06 | 内核：调度器（instance 调度、thunk 调度） | `kernel-scheduler.md` | `arch/04_scheduler.md`（12-03）、`arch/scheduler/` 4 篇、`arch/node_exector.md`、`workflow/workflow service.md` | 合并 | README 写明调度器核心仍是 OPTask，Function Instance 的替换没做完；文章按现状写，规划单列 |
| D07 | 内核：RDB + DFS + NamedStore | `kernel-storage.md` | `arch/buckyos 数据落盘架构方向.md`（12-02）、`arch/rdb_mgr 数据分区改进需求.md`、`arch/应用对象桶 Bucket 设计.md`；cyfs-ndn `doc/NamedFileSystem_*.md`、`doc/NDM Protocol/overview.md` | 合并 | 素材多是需求稿和方向稿，要逐项对照实现 |
| D08 | 内核：cyfs-gateway | `kernel-gateway.md` | `arch/06_network_and_gateways.md`、`arch/gateway/` 8 篇；cyfs-gateway `doc/tunnel框架.md`、`doc/process_chain_core_model.md` | 合并 | |
| D09 | frame service | `frame-services.md` | `arch/01_overview.md`、`src/readme.md` | 新写 | 短文：这一层的边界和约定。服务清单在 D27 |
| D10 | 应用层：应用分类 | `app-layer.md` | `pikg/types.md` §1–2、`app_service/BuckyOS App基础设施职责边界.md`、`sdk/buckyos app.md`（03-07，旧） | 合并 | 大纲原文是“应用分”，按“应用分类”写。和 S05 共用一张类型表，以 `pikg/types.md` 为准 |
| D11 | AI OS 概述：Agent Loop、AICC、Agent Tools、AiWorkspace、Agent Network | `aios-overview.md` | `llm_context/readme.md`、`llm_context/why behavior loop.md`、`aicc/AICC.md`、`llm_context/agent_tool/readme.md`、`workspace/BuckyOS AI Workspace 分层架构.md`、`product/BuckyOS 完整规划.md` | 合并 | 五节各写一屏。Agent Network 一节讲 Agent 之间怎么互相找到、通信和结算（DID、消息通道、钱包地址），没有成型素材，只有 `buckyos介绍.md` 里的一段 |
| D12 | 要解决的问题：自由互联网 | `why-open-internet.md` | 没有成型文章，见 5.4 | 新写 | owner 执笔，留空等稿 |
| D13 | 要解决的问题：AIOS，AI 时代软件会变成什么样 | `why-aios.md` | `workspace/BuckyOS AI Workspace 分层架构.md` §一、`product/BuckyOS 完整规划.md` | 新写 | owner 执笔：vibe coding 易、vibe deploy 难；需要更高程度的抽象 |

**核心组件**

| 编号 | 大纲节点 | 文件 | 素材 | 方式 | 备注 |
| --- | --- | --- | --- | --- | --- |
| D14 | 内核流程：boot，分布式系统需要外部信息启动 | `flow-boot.md` | `arch/02_boot_and_activation.md`（11-23）、`arch/BuckyOS Booting阶段 resolve-did-document的特殊处理说明.md`、`arch/gateway/zone-boot-config与zone-gateway.md`、`设备激活协议.md`、`sdk/introduce/Chapter3 Start zone.md` | 合并 | |
| D15 | 内核流程：调度器的驱动力 | `flow-scheduler-loop.md` | `arch/04_scheduler.md`、`arch/scheduler/scheduler_final.md`、`sdk/introduce/Chapter4 Service lifecycle.md` | 合并 | D06 讲调度器调度什么，这篇讲什么触发一轮调度、结果怎么收敛到节点 |
| D16 | 内核流程：kRPC e2e | `flow-krpc.md` | `arch/08_api_runtime.md`（11-24）、`sdk/runtime-login.md`、`arch/gateway/service selector.md`、`sdk/introduce/Chapter2 Acess app.md`；buckyos-base `src/kRPC/readme.md` | 合并 | |
| D17 | 内核流程：kevent + kmsg | `flow-kevent-kmsg.md` | `arch/kevent/kevent.md`（11-24）、`arch/kevent/kevent_ringbuffer.md`、`arch/kmsg.md` | 合并 | |
| D18 | rtcp 协议的设计：基于 DID 的 TLS | `rtcp.md` | cyfs-gateway `doc/rtcp/rtcp.md`（RTCP v4 协议与实现） | 摘要 | 主文档在 cyfs-gateway 仓库 |
| D19 | cyfs 协议：新的 Content Network | `cyfs-protocol.md` | cyfs-ndn `doc/CYFS Protocol/CYFS Protocol.md` | 摘要 | 主文档是 0.91 修订草案，自述领先于现有实现；摘要里要分清已实现和未实现 |
| D20 | 权限与隐私 | `permission-and-privacy.md` | `arch/07_identity_and_rbac.md`、`arch/10_user_lifecycle_and_permissions.md`、`arch/BuckyOS Security Arch.md`、`arch/verify-hub/` 8 篇；websdk `doc/从开发者视角理解BuckyOS的分布式权限系统.md` | 合并 | 权限的素材充足，隐私部分基本要新写 |

**AIOS（OpenDAN）、aiworkspace、系统服务**

| 编号 | 大纲节点 | 文件 | 素材 | 方式 | 备注 |
| --- | --- | --- | --- | --- | --- |
| D21 | xllm：llm context | `xllm-llm-context.md` | `llm_context/LLM Context 设计.md`（120 KB）、`llm_context/readme.md`、`llm_context/xllm_rust_sdk.md`、`llm_context/xllm_ts_runtime.md`、`product/xllm/PRD.md` | 合并 | xllm 是什么的总述放在这一篇开头 |
| D22 | xllm：agent runtime | `xllm-agent-runtime.md` | `llm_context/AgentRuntime 设计.md`、`opendan/OpenDAN Agent-Session-Runtime.md`（12-02）、`opendan/NewOpenDANRuntime.md` | 合并 | |
| D23 | xllm：cmd_skills | `xllm-cmd-skills.md` | `sdk/skill-dev-quickstart.md`（12-02）、`notepads/opendan-cmd-skill-todo.md`、`notepads/opendan-skills-system-todo.md`、`src/apps/jarvis_agent/agent/cmd_skills/` | 合并 | 讲机制；怎么写一个 skill 在 S11 |
| D24 | agent session：AIOS 里的 process | `agent-session.md` | `opendan/OpenDAN Agent Session架构设计.md`（198 KB）、`opendan/protocol/README.md` 及 Session Directory、Control、Input 三份协议 | 合并 | 素材量最大的一篇，要先定“像进程”这条主线再取材 |
| D25 | aiws 是更高的抽象，更适合 code agent 开发现代互联网应用 | `aiws-for-code-agents.md` | `workspace/BuckyOS AI Workspace 分层架构.md`、`workspace/hello-controls/README.md`、`workspace/kernel/05`、`08` 两章、`notepads/aiws-ai-native-kernel-upgrade-prd.md` | 新写 | 观点文章，和 D13 呼应 |
| D26 | aiworkspace | `aiworkspace.md` | `workspace/kernel/README.md` 及 13 章、`workspace/BuckyOS AI Workspace 实现的核心设计.md` | 合并 | |
| D27 | 系统默认服务介绍 | `system-services.md` | 各模块的主文档：`control_panel/`、`aicc/`、`message_hub/`、`task_mgr/`、`workflow/`、`repo_service/`、`nfs_server/`、`homestation/`、`app_service/`、`arch/verify-hub/` | 合并 | 每个服务一节：做什么、入口、数据放在哪。清单以 `src/bucky_project.yaml` 的模块为准 |
| D28 | 术语表（为翻译增补） | `glossary.md` | `AGENTS.md` 的“常用术语与领域知识”、`arch/zone_did和host_name用语统一.md` | 新写 | 3.2 第 10 条 |

### 5.2 `sdk/`：面向第三方开发者

**Hello BuckyOS 与快速了解**

| 编号 | 大纲节点 | 文件 | 素材 | 方式 | 备注 |
| --- | --- | --- | --- | --- | --- |
| S01 | 搭建开发环境 | `dev-environment.md` | 根目录 `README.md` 的 Getting Started、`sdk/app-dev-quickstart.md` §1、§3（12-02）、`windows_wslc.md` | 合并 | README 里的构建步骤和这篇重复，README 改成只留最短路径加链接（T2） |
| S02 | buckyos runtime 介绍 | `runtime.md` | `sdk/buckyos-api-runtime.md`（10-28）、`sdk/runtime-login.md`（11-24）、`arch/08_api_runtime.md`、`arch/11_env_contract.md` | 合并 | |
| S03 | 优先使用 TypeScript 进行开发 | `typescript-first.md` | websdk `README.md`、`SDK.md`；`llm_context/xllm_ts_runtime.md` | 新写 | |
| S04 | 简单快捷地介绍 BuckyOS | `buckyos-in-brief.md` | 根目录 `buckyos介绍.md`、README 的 What's in Beta2.2、`sdk/introduce/` 四章（03-30） | 新写 | `sdk/introduce/` 是没写完的《BuckyOS 设计与实现》，前四章可取材 |
| S05 | App 类型，应该开发哪一种 | `app-types.md` | `pikg/types.md` §1–2、websdk `doc/modules/pikg.md` | 新写 | 六类各一节，链到 S06–S11。Agent 模板、扩展工具、本地模型面向高级开发者，只在文末列出名字 |
| S06 | aiws 扩展 | `app-aiws-extension.md` | `workspace/hello-controls/README.md`（25 KB）、`workspace/control-examples/README.md` | 改写 | 示例控件在 T0 挪到 `src/frame/aiworkspace/examples/`，文章链接过去 |
| S07 | static web app | `app-static-web.md` | websdk `README.md`、`doc/modules/pikg.md`（`--kind static-web`） | 新写 | |
| S08 | script host app | `app-script-host.md` | `app_service/rust_app_loader.md` §9.2（Host Script App）、websdk `doc/modules/pikg.md`（`--kind script`） | 新写 | 素材最少。动笔前先在 DV 上跑通一个 script 应用 |
| S09 | 移植传统 app | `app-port-existing.md` | `sdk/app-dev-quickstart.md`、`sdk/app-package-config.md`（11-24）、`sdk/用任意docker快速创建app.md` | 改写 | |
| S10 | self-host group | `app-self-host-group.md` | `sdk/扩展self-host-group.md`（12-03，45 KB）、`message_hub/BuckyOS Self-host Group的应用扩展架构设计.md` | 改写 | |
| S11 | skills（owner 增补） | `app-skills.md` | `sdk/skill-dev-quickstart.md`（12-02）、websdk `doc/modules/pikg.md` 的 skill 一节、`test/skills_pikg_sample/` | 改写 | 怎么写、打包、安装一个 skill；机制在 D23 |

**企业版与运维**（`sdk/enterprise/`）

| 编号 | 内容 | 文件 | 素材 | 方式 | 备注 |
| --- | --- | --- | --- | --- | --- |
| S12 | BuckyOS 企业版：是什么，和 Desktop、标准版的区别，本目录导航 | `enterprise/README.md` | `product/BuckyOS 版本规划.md` §1–3 | 新写 | 短文 |
| S13 | 企业部署指南 | `enterprise/deploy.md` | `sdk/buckyos-deploy.md`（11-23） | 改写 | |
| S14 | DNS 服务商接入：总览加每家一页 | `enterprise/dns-providers/`（21 个文件） | `user/dns-providers/` 21 篇（11-24） | 移入并校对 | 保持一家一页、文件名等于服务商 id，激活页按 id 拼地址 |
| S15 | 自备证书 | `enterprise/custom-cert.md` | `user/自备证书.md`（11-23） | 改写 | |
| S16 | 路径与端口 | `enterprise/paths-and-ports.md` | `path_usage.md`（12-03）、`port_usage.md`（12-03） | 合并 | `path_usage.md` 里应用视角的部分同时是 S09 的素材 |
| S17 | 关键数据与备份恢复 | `enterprise/backup-and-key-data.md` | `key data.md`（12-01）、`notepads/buckyos-app-backup-restore-todo.md` | 改写 | |
| S18 | websdk 参考手册 | 先不做 | websdk `doc/modules/` 19 篇 | — | `sdk/README.md` 里先链到 websdk 仓库的模块文档 |

合计 45 项：`doc/` 28 篇，`sdk/` 17 项（S14 是一组 21 个文件）。新写 11 篇，其中 D12、D13 由 owner 执笔；摘要 2 篇；改写 8 篇；合并 23 篇；移入 1 组。

### 5.3 大纲之外的现有文档

owner 对 Q8 的答复只说到运维类文档，已按它落到 `sdk/enterprise/`。其余几类按下面的默认做法留在 `design/`，T4.1 再看：

| 文档 | 内容 | 做法 |
| --- | --- | --- |
| `sdk/conversation-embed.md`、`message_hub/System Notify.md` | 在 App 里嵌入对话、给用户发通知 | T4.1 决定是否增补到 `sdk/`，篇幅短，可直接改写 |
| `sdk/OpenDAN_Agent_Dev_Guide.md`（12-02） | 开发 Agent 模板 | 留在 `design/`。Agent 模板是面向高级开发者的类型，S05 文末“深入阅读”链接过去 |
| `sdk/SSO.md`（12-02）、`sdk/cross-zone-communication.md`（11-28）、`sdk/context ext.md`、`key url.md` | Web SSO、跨 Zone 通信、内容扩展机制、URL 规范 | 留在 `design/`，等 websdk 参考手册立项时一起处理 |
| `pikg/format.md`、`pikg/types.md`、`pikg/README.md` | PIKG 的权威文档，12-01 冻结，和实现一致 | 符合 3.3 对 `sdk/` 的定位，第三方打包直接依据它，websdk 文档和 Jarvis skill 已经在链接它。建议 T4.1 移入 `sdk/`（`pikg-format.md`、`pikg-types.md`），不重写 |
| `aicc/frozen_user_api.md`、`opendan/protocol/` 的各份协议 | 已冻结或由实现反写的规范 | 同样是定稿的设计。T4.1 逐份看是否移入 `sdk/` 或 `doc/`；不移的留在 `design/` |
| `BuckyOS 系统故障的诊断和恢复(beta3).md`、`arch/Reset & Unbind.md` | 标题像运维文档，内容是规划和产品语义 | 留在 `design/`，不进 `sdk/enterprise/` |

### 5.4 D12 的素材：搜索结果

owner 的说明：自由互联网是对 GNU 的发展；之前有过一次 speech；没有合适的文章就留空，由 owner 来写。

- **本地没有这篇文章。** 在 `/home/lzc/projects` 下的全部仓库里搜索“自由互联网”“Free Internet”“自由软件”“GNU”“Stallman”，没有命中任何论述性的文字；`GNU` 只出现在许可证说明里。那次 speech 的文稿或录像也不在这台机器上。
- **仓库里只有零散的相关段落**，可以当引文，不够成文：根目录 `buckyos介绍.md` 的“新的范式”一节、`arch/认识BNS.md`、cyfs-ndn `doc/CYFS Protocol/History.md` 与 `Content Network.md`、`sdk/introduce/` 的前言。
- **我没有用项目名或你的名字去网上搜那次 speech**，那需要把它们发给搜索服务。你把链接或文稿贴过来，我就把它整理成 D12 的素材。
- **GNU 这条线上的公开文献**，可以作为 D12 的引用背景：
  - Richard Stallman，[Who Does That Server Really Serve?](https://www.gnu.org/philosophy/who-does-that-server-really-serve)：服务器上的自由软件解放的是运营者，不是服务的用户。
  - Eben Moglen，[Freedom in the Cloud](https://softwarefreedom.org/events/2010/isoc-ny/FreedomInTheCloud-transcript.html)（2010 年 2 月，ISOC 纽约分会）：提出只运行自由软件的廉价个人服务器，后来成为 [FreedomBox](https://en.wikipedia.org/wiki/FreedomBox)。和“一键架设 personal server”是同一个问题。
  - [RFC 9498, The GNU Name System](https://www.rfc-editor.org/rfc/rfc9498.html)（2023 年 11 月）：GNU 自己的去中心化名字系统，可以和 BNS 对照。
  - AGPL：GNU 针对网络服务的许可证，本仓库自有代码用的就是 `AGPL-3.0-only`。

## 6. 任务清单

### T0 把测试和构建的数据挪出 `doc/`

- [x] T0.1 `doc/fixtures/` → `src/kernel/buckyos-api/testdata/`，改 8 处 `include_str!`。
- [x] T0.2 `doc/opendan/protocol/fixtures/`、`schema/` → `test/opendan/`。改 `lib_opendan` 的 `tests/fixtures.rs` 和 `fixture_paths.rs` 里写死的前缀、`homestation` 3 处、`buckyos-agent` 3 处、Desktop 2 处；改 `opendan/protocol/README.md` 里的生成命令和指引。不重新生成夹具。
- [x] T0.3 `doc/workspace/hello-controls/`、`control-examples/` → `src/frame/aiworkspace/examples/`，改 5 个测试文件和 `src/frame/aiworkspace/README.md` 的链接。
- [x] T0.4 `protocol_clients.md`、`provider_operation_bindings.md` → `src/frame/aicc/`；`aicc_e2e_test_requirements.md` → `test/aicc_test/acceptance/`。改 4 个 Rust 测试、2 个 TS 文件、`logical_entrypoint_baseline.json` 里的来源字符串、`harness/SKILLS/aicc-e2e-test`，`doc/aicc/README.md` 里对这三篇的指引改成新路径。
- [x] T0.5 `test/canvas_e2e/cases.mjs` 的 `runPath` 和 `.gitignore` 改到 `test/canvas_e2e/runs/`；删 `dev-tests.yml` 的 `doc/aicc/**`。
- [x] T0.6 按 4.4 的前两条验收。T0 可以先于其他任务单独提交。

### T1 改名为 `design/`

- [x] T1.1 合入或暂存所有涉及 `doc/` 的在途改动。
- [x] T1.2 `git mv doc design`，根目录的三个旧文件移到 `design/archive/`，单独提交。`licensing.md` 在同一个提交里留在 `doc/licensing.md`，打包脚本每个提交都能找到它。
- [x] T1.3 写前缀替换脚本并执行，覆盖 4.3 的各行；单独提交。
- [x] T1.4 改 `AGENTS.md`：目录地图和正文里的文档路径；新增一节写 3.3 的三类文档分工和两条联动维护的约定。改 `harness/SKILLS/` 的 3 个 skill。
- [x] T1.5 写 `design/README.md`。
- [x] T1.6 buckyos-websdk、cyfs-gateway、cyfs-ndn 各自改掉指向旧路径的链接。
- [x] T1.7 按 4.4 的第三条验收。

### T2 骨架

- [x] T2.1 建 `doc/`、`sdk/`、`sdk/enterprise/` 及各自的 `zh_CN/`、`fr/`、`images/`。
- [x] T2.2 `licensing.md`：中文原文移到 `doc/zh_CN/licensing.md`，同一个提交里译出英文版放在 `doc/licensing.md`。
- [x] T2.3 `user/dns-providers/` 移入 `sdk/zh_CN/enterprise/dns-providers/`，同一个提交里译出英文版（21 页合计 42 KB）放在 `sdk/enterprise/dns-providers/`，再改 `DnsApiPanel.tsx` 的地址和 9 种语言的文案。在这之前，T1.3 的脚本已经把地址改到 `design/`，中间没有打不开的阶段。Jarvis skill 的 7 个地址同理：先由脚本指到 `design/`，对应的文章在 T3 写出来以后再改。
- [x] T2.4 写两个目录的中文目录页（`zh_CN/README.md`）：按第 5 节列出全部文章和状态。
- [x] T2.5 改写根目录 README：顶部语言切换加法语；新增 Documentation 一节，指向 `doc/` 和 `sdk/`；Getting Started 缩成最短路径，细节链到 S01。同步 `README_zhCN.md`，新增 `README_fr.md`。
- [x] T2.6 写 `doc/zh_CN/glossary.md` 初稿（D28）。

### T3 选题与提取（中文稿）

按读者价值和素材成熟度排的顺序，前一批不依赖后一批：

- [x] T3.1 入口：D01、D02、S04、S05。
- [x] T3.2 第三方开发者的最短路径：S01、S02、S09、S07、S03。
- [x] T3.3 内核组件与流程：D05、D06、D08、D14、D15、D16、D17、D07。
- [x] T3.4 其余 App 类型：S06、S10、S11、S08。
- [x] T3.5 企业版与运维：S12、S13、S15、S16、S17（S14 已在 T2.3 移入，这里校对）。
- [x] T3.6 AIOS：D11、D21、D22、D23、D24、D26、D25。
- [x] T3.7 协议与权限：D03、D04、D18、D19、D20。
- [x] T3.8 系统服务：D27、D09、D10。
- [ ] T3.9 owner 执笔：D12、D13。可以和上面任何一批并行。未写；两个目录页里这两行标“撰写中”、不带链接，`t4check` 和 `doc_translations.py check` 都不要求它们存在。

每篇的做法：从表里的素材取材，写成中文稿放进 `zh_CN/`；文末写“对应实现”一节；素材之间有矛盾时以代码为准，并在稿子末尾的“待核对”里记下来，留给 T4。

### T4 整体 Review 与对照实现完善

- [x] T4.1 选题 Review：通读目录页和每篇的提纲，调整合并拆分，决定 5.3 的增补，检查重复（D03 与 D12、D06 与 D15、D10 与 S05、D11 与 D21–D26、D23 与 S11）。
- [x] T4.2 逐篇对照实现。每篇的验收：
  - 文中的每个事实（端口、路径、配置键、命令、接口名）都能指到当前代码的位置；
  - 文中的每条命令在当前构建的 DV 环境里实际执行过；
  - 尚未实现或只实现了一部分的内容，按 3.3 标为规划，不和已实现的混写；
  - “对应实现”一节列全了文章描述的源码路径；
  - “待核对”清空；
  - 链接全部有效，正文没有指向 `design/` 的链接。

  例外：本机开发 Zone 做不到的命令没有执行，按代码核对：多 OOD、Windows/WSLC 与 macOS（LaunchAgent、Desktop 安装包）、全新机器上的安装器与 release 激活、真实的跨 Zone 和 SN 中继、以 root 运行的 node_updater 导出导入、`start.py`/`build.py` 等重装重启脚本（Review 规定不在共用的开发 Zone 上跑）。`buckycli@<用户>` 会话在开发 Zone 上拿不到（Zone 没装 `buckycli`），依赖它的 `aiws library install` 和 `--policy local-developer` 也按代码写。
- [x] T4.3 原文被新文章完全取代的，从 `design/` 删除并改掉引用。

### T5 翻译

- [x] T5.1 定翻译任务：输入一篇中文稿和术语表，输出英文稿和法文稿，写入来源哈希；写检查过期译文的脚本。
- [x] T5.2 中文稿在 T4 定稿一篇，翻译一篇。先英文后法文。`licensing.md` 和 S14 的英文版已在 T2 译出，这里补法文。
- [x] T5.3 英文稿抽查：D01、S01、S05 三篇人工通读，确认术语和命令没有被译坏。

## 7. 裁决记录

owner 2026-12-03 分两轮写回，引号里是原话。没有待定的问题。

| 问题 | owner 的答复 | 落在哪里 |
| --- | --- | --- |
| Q1 `sdk/` 的位置 | “和 doc 并列” | 3.1 |
| Q2 现有文档的去处 | 第一轮：“测试依赖 doc/目录不是很合适，列出一下？” 第二轮，对“继续承担内部设计文档的角色、叫 `design/`”的建议：“按你的建议，我们的逻辑是，doc/sdk 目录放的都是定稿的设计（和现在的实现对的上），或则包含一些规划的设计。但不会有落后实现的设计。实现阶段的讨论一般放在notepads” | 测试数据的清单在 2.1，挪走的任务是 T0；目录叫 `design/`；三类文档的分工和联动维护的约定在 3.3 |
| Q3 不再维护的根目录文件 | “按你的建议” | 4.1：三个旧文件进 `design/archive/`，`Contributor Guide.md`、`DAO Rules.md` 留在根目录 |
| Q4 已发出去的旧路径 | “breaking change,不用管，直接调整” | 4.2 第 5 条：不留跳转文件 |
| Q5 `[richtext]` | “这个可能要深度搜索一下，是对GNU的发展。没有合适的文章就留空我来写，我之前有过一个speech” | 5.4：本地没有，D12 留空等稿 |
| Q6 粒度 | “我给的是大概的参考方向，具体你可以结合实际实现和篇幅来拆” | 第 5 节开头 |
| Q7 App 类型 | “增加skills把，其它的几个类型是面向高级开发者的” | S05 六类、新增 S11 |
| Q8 大纲之外的文档 | “运维类的文档可以放在sdk的企业版目录” | S12–S17；其余几类见 5.3 |
| Q9 “企业版目录”是子目录 `sdk/enterprise/`；`licensing.md` 留在 `doc/licensing.md` | “好” | 3.1、3.2 第 2 条、2.1 的 C 组 |
| Q10 D04 讲内容怎么发布、收录、消费和确权，Agent 是其中的发布者和消费者；D11 的最后一节讲 Agent 之间怎么互相找到、通信和结算 | “是这个意思。” | D04、D11 |

### 7.1 实施时的决定（不是 owner 裁决，owner 可以推翻）

| 问题 | 决定 | 理由 |
| --- | --- | --- |
| 5.3：`sdk/conversation-embed.md`、`message_hub/System Notify.md` | 增补两篇 SDK 文章 `sdk/zh_CN/app-conversation-embed.md`（S19）、`sdk/zh_CN/app-notify.md`（S20），目录页新增“应用能用的系统能力”一节；原 `conversation-embed.md` 删除 | 篇幅短，第三方应用直接要用 |
| 5.3：`pikg/format.md`、`pikg/types.md`、各份协议规范 | 留在 `design/`，文章在“深入阅读”里链接 | 这些文档带 owner 裁决记录和大量 `design/` 内部链接，搬进 `sdk/` 等于重写；PIKG 的对外说明已经写进 S05 和各类型文章 |
| 拆分 | 不新建文章文件。D15（启动）删掉与 D05 重复的部分；`permission-and-privacy` 约 6400 字，超过 6000 字的建议上限，保留一篇 | 身份、登录、RBAC 是同一条链路，拆开读者要来回跳 |
| 内容的权威位置 | 端口和目录：`sdk/zh_CN/enterprise/paths-and-ports.md`；系统服务清单：`doc/zh_CN/system-services.md`；身份、登录、RBAC：`doc/zh_CN/permission-and-privacy.md`；应用怎么拿身份和调用服务：`sdk/zh_CN/runtime.md`；给开发者的 App 类型对比：`sdk/zh_CN/app-types.md`；系统怎么承载各类应用：`doc/zh_CN/app-layer.md` | 同一个事实只在一篇里写全，别处链接过去 |
| 多 OOD | 一律标“规划（部分实现）” | 当前每个 OOD 上的 system-config 是独立的单机存储，OOD 之间不复制 |
| kevent、kmsg 的鉴权 | 按代码现状写在讲权限边界的地方 | kevent 的 HTTP 入口不要求令牌，kmsg 不检查调用方权限；要不要收紧是 owner 的问题 |
| T4.3 | 删除被完全取代的 `user/自备证书.md`、`port_usage.md`、`sdk/conversation-embed.md`、`arch/02_boot_and_activation.md`、`arch/03_system_config.md`、`arch/04_scheduler.md`、`sdk/skill-dev-quickstart.md`、`sdk/用任意docker快速创建app.md`，引用改到新文章，`design/README.md` 记了对照表。保留 `sdk/introduce/Chapter3 Start zone.md`（一本书的一章）、`sdk/app-dev-quickstart.md`（还有 `command describe` 和给 Coding Agent 的入口）、`windows_wslc.md`、`arch/kmsg.md` | 只删内容全部被覆盖、没有文章以外价值的 |
| 术语 | 收录者用 curator / curateur（CYFS 协议文档的用词），术语表注明 HomeStation 界面叫 Collector；Chunk 作为对象类型首字母大写 | 协议用词和界面用词不同时，文档跟协议，术语表写明界面上的叫法 |
| 法文排版 | `: ; ? !` 前和 `« »` 内侧用 U+00A0，写进 `harness/SKILLS/doc-translate/SKILL.md` | 各篇译文统一 |

## 8. 风险

- **改名会和并行的开发冲突。** 涉及 900 多个文件，这台机器上常有多个会话同时改同一棵树。T1.2 和 T1.3 要在同一个时间窗口里连续做完。T0 没有这个问题，可以先做。
- **已发布版本的链接会失效。** 这是 Q4 定下的取舍：激活页的“查看服务商说明”和 Jarvis skill 里的参考地址，在旧版本里会打不开。Route 53 和阿里云 DNS 的接入要用到说明页里的策略文本，旧版本的用户得自己到新路径去找。
- **“不落后于实现”是持续的成本。** `doc/`、`sdk/` 的 45 项以后每次改到对应的实现都要同步改中文稿并重新翻译。约定写进 `AGENTS.md` 以后靠每次变更时执行，没有自动检查；“对应实现”一节列得不全的文章会被漏掉。
- **素材的时效不齐。** 表里标了日期：`arch/01_overview.md`、`03_system_config.md`、`sdk/introduce/` 是半年前的；调度器、存储的素材里有相当一部分是规划而不是实现。T4.2 的工作量主要在这里。
- **英文是默认语言但不是原文。** 中文稿定稿到英文稿生成之间，英文目录页会出现 `Chinese only` 的条目。第三方开发者最先看的几篇（D01、S01、S04、S05）应当最先翻译。
