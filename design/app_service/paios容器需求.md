# BuckyOS App + OpenDAN 的容器与卷升级技术需求文档



## 1. 背景

BuckyOS 早期的容器模型强调“镜像无状态、数据在宿主机”：

1. Docker 镜像只承载二进制与运行环境。
2. 所有持久化状态都通过挂载（mount）进入容器。
3. Docker 容器本身不保存业务状态，容器只是特殊的进程启动方式。

这一模型在数据安全、权限控制、备份恢复上非常清晰：宿主机文件系统是数据事实来源，容器不是数据边界。

但随着 ScriptHost 类应用与 OpenDAN Agent 类应用的发展，该模型出现了明显分叉：

- **ScriptHost App** 需要在容器中运行 TypeScript（Deno）与 Python（uv）脚本，并隔离各自的 npm/pip/uv 依赖。
- **OpenDAN Agent App** 天然存在提示词、规则、脚本的本地自演化、自修改与上游版本合并需求。

继续坚持“容器绝对无状态 + 全部状态只在宿主机明文目录中”的旧模型，会导致跨平台实现复杂度、运行不稳定性、权限语义分裂与维护成本持续上升。因此需要将容器与卷模型升级为统一、显式、可诊断、可迁移的新架构。

## 2. 当前问题

### 2.1 ScriptHost 的依赖安装成本与不稳定性

ScriptHost 的脚本主体可以放在宿主机上，但其运行依赖并不适合在每次容器重启时重新安装：

- 每次启动重新安装依赖会显著增加启动时间。
- 复杂 pip/npm/uv 依赖在“每次重建都重新安装”的模式下会引入随机失败。
- 同一个应用在首次安装成功后，本应进入相对稳定状态；但无状态容器会让这种稳定性无法保留。

当前“为每个 App 单独挂一个 dependency volume”的方案，只解决了一部分问题，但语义仍偏向“半临时缓存”，没有形成统一、清晰的状态边界。

### 2.2 只读脚本挂载无法真正阻止运行期自修改

对于脚本类应用，过去将宿主机脚本目录以只读方式挂入容器，目的是限制应用在运行时修改自身代码。但实践中：

- 应用可以把真正逻辑转移到可写的依赖区。
- 应用可以通过依赖升级、下载 loader、动态拉取代码等方式绕过“原始脚本只读”的限制。
- 在供应链安全本身未被根本解决的前提下，“只读挂载原始脚本”并不能构成真正有效的安全边界。

因此，系统需要承认“运行期可变代码”这一事实，并把它限制在明确的、可重置的私有边界内，而不是依赖一个容易被绕过的伪不可变模型。

### 2.3 OpenDAN 现有 COW 合并方案过于复杂且跨平台脆弱

OpenDAN Agent 一开始就存在自改提示词、角色描述、流程规则与任务处理脚本的需求。现有方案依赖文件系统级 COW/覆盖语义来合并：

- 上游开发者发布的版本
- Agent 本地自演化后的版本

这一方案在 Linux 上尚可实现，但在 Windows/macOS + Docker Desktop + 不同文件系统/不同 Docker 引擎版本下，细节复杂、兼容性差、问题多发，已经成为持续演进的阻力。

### 2.4 Agent 与普通 App 的安全模型正在分叉

当前一条分支强调 ScriptHost 运行期尽量不可变，另一条分支则允许 OpenDAN 进行自演化。这导致：

- 两类 App 的容器管理逻辑逐渐分裂；
- 安全边界、权限控制、升级机制不一致；
- “Agent 只是特殊 App”这一根本原则开始被削弱。

长期看，这会让安全模型失控，尤其不适合生产环境。

### 2.5 Desktop 与标准独立安装环境需要统一语义

未来 Desktop 环境与标准独立安装环境都需要支持同样的 App/Agent 生命周期、卷语义与迁移路径。如果继续依赖不同平台文件系统的特殊行为，后续迁移与兼容成本会持续放大。

### 2.6 Agent 能力扩展与镜像能力分层的缺失

随着意图引擎的分层设计落地，Agent 的工作被划分为两层：

- **工作层（Worker）**：Agent 只能组合既有 CLI 工具或使用 Deno 做编排，不得在运行期安装新依赖。这一层要求运行环境确定、无编译工具链、失败面小、启动快。
- **工匠层（Crafter）**：由专门的 Agent 负责打造新 CLI 工具（通常涉及 Python 及其原生依赖编译），产物以工具包形式交付给工作层使用。

当前系统只提供一种 App/Agent 镜像，无法表达这种分层：

- 若统一用“完整带编译工具链”的镜像，则工作层 Agent 运行环境臃肿、启动慢、攻击面大，且无法对“是否允许扩展工具集”做权限隔离。
- 若统一用“精简运行时”的镜像，则工匠 Agent 无法完成编译与依赖安装任务，打造新兵器的能力无处落地。
- Python 依赖链的复杂性（需要 dev headers、系统库、多版本 Python、跨语言工具链）若污染到工作层镜像，会严重放大镜像体积与失败率，抵消工作层“确定性执行”的设计价值。

因此，系统需要在镜像层引入一种明确的能力分层，使得“运行既有能力”和“构造新能力”这两件事运行在不同的镜像与权限边界中，而不是混在同一个镜像里。该分层还应当作为用户侧的可控开关：默认只启用工作层能力，工匠层能力由用户显式开启。

## 3. 设计目标

本次升级的核心目标如下：

1. **统一 BuckyOS App 与 OpenDAN Agent 的容器管理模型。**
2. **引入“应用实例卷（Instance Volume）”作为应用私有可变状态的标准承载体。**
3. **将“应用私有状态”与“外部业务数据/共享数据”明确分离。**
4. **让容器仍然保持可重建，但不再要求应用的全部可变内容都放在宿主机明文目录中。**
5. **用文件级同步/合并替代文件系统级 COW，实现跨平台一致性。**
6. **允许运行期代码与依赖发生变化，但必须局限在可重置、可诊断、可回退的实例边界内。**
7. **坚持默认最小权限原则，权限扩大必须通过显式挂载或显式工具能力完成。**
8. **为安全模式、故障诊断、卷重建、迁移升级提供统一基础。**
9. **在镜像层引入工作镜像（Worker Image）与工匠镜像（Crafter Image）的明确分层，使“运行既有能力”与“构造新能力”位于不同的镜像与权限边界，并默认关闭工匠能力。**
10. **引入ExtTool Volume,解决新工具的安装与分发的问题**

## 4. 非目标

本次升级不以以下事项为目标：

1. 不让 App/Agent 默认获得宿主机全盘访问权。
2. 不把“运行期代码绝对不可变”作为硬性安全承诺。
3. 不在第一阶段解决所有 npm/pip/uv 等供应链安全问题。
4. 不在第一阶段实现跨 App 的智能依赖去重与全局共享缓存最优解。
5. 不允许以直接共享私有实例卷的方式实现 App 间协作。
6. 不要求工匠镜像默认启用；打造新兵器始终是一项需要用户显式授权的能力。
7. 不要求工匠镜像本身作为工具交付物；工匠镜像只是生产工具的场所，交付给工作层的是独立的工具包。
8. 不再第一个版本实现工匠镜像

## 5. 核心概念与术语

### 5.1 镜像（Image）

应用镜像只承载基础运行环境、启动器与必要二进制。镜像本身应尽量保持无状态与可重复构建。

根据承担的角色，系统区分两类镜像：

- **工作镜像（Worker Image,paios/aios）**：对应意图引擎的工作层。只包含运行时、脚本语言（Deno、受限的 Python）与一组预置的 CLI 工具，不包含编译工具链、不包含完整的 dev headers、不允许在容器内通过包管理器安装新的系统级依赖。工作镜像是所有 App/Agent 默认运行环境。
- **工匠镜像（Crafter Image）**：对应意图引擎的工匠层。在工作镜像的能力基础上，额外叠加完整的编译工具链、多版本 Python、Rust/Go 等语言工具链、系统 dev headers、测试框架，以及“模拟工作镜像环境”的验证能力，用于打造新的 CLI 工具或工具包。

工匠镜像在文件系统继承关系上是工作镜像的超集，但两者在运行角色、权限边界、默认可用性、资源预期上是不同的，不得被视为同一个镜像。

### 5.2 工具包（Tool Package）

工匠层产出的交付物。工具包不是镜像，而是一个独立的、可被工作镜像加载的能力单元，至少包含：

- 可执行入口与 bundle 的非系统库依赖
- 能力描述（schema）
- 构建元数据（版本、哈希、作者/工匠 Agent、构建环境）
- 所需的工作镜像侧系统依赖声明
- 验收测试用例

工具包通过统一的ExtTool Volume进入工作镜像的能力视图，成为工作层 Agent 可组合的 CLI 工具。工作层 Agent 只看到工具包暴露的 CLI 接口，不关心其内部实现语言与构建过程。

### 5.3 运行时容器（Runtime Container）

容器是由镜像创建出的运行实例。容器本身可以是短生命周期、可删除、可重建的；持久化语义不再依赖容器文件系统本身，而依赖外部卷与显式挂载。

### 5.4 上游发行内容（Release Source）

由 BuckyOS 发布体系或应用开发者发布的、具有明确版本与哈希语义的原始代码/脚本/规则内容。该内容在系统视角下是只读、可校验、可替换的。

### 5.5 应用实例卷（Instance Volume）

每个应用实例拥有的私有可写卷。用于承载：

- 运行时重要缓存
- 依赖安装结果
- 本地可变代码/工作副本
- OpenDAN 的本地演化提示词/规则/脚本
- 其他可重建但不适合每次启动都重新生成的私有运行状态

实例卷不是纯 cache，也不是跨 App 共享存储；它表示“应用实例自己的可变私有层”。

### 5.6 外部数据挂载（External Mount）

由系统显式挂入容器的宿主机目录或系统文件系统目录。用于承载：

- 用户文档
- 业务数据
- 需要长期保留的数据
- 需要被多个 App 共享的数据

### 5.7 共享数据目录（Shared Data）

若多个 App 需要共享数据，必须通过系统认可的外部挂载路径实现，而不是直接共享某个 App 的实例卷。

### 5.8 安全模式（Safe Mode）

应用启动时不使用原有实例卷，而改用新的空卷或临时卷启动的模式。用于故障隔离、诊断、回滚验证。

## 6. 目标架构

### 6.1 统一分层模型

升级后的统一模型如下：

```text
[Immutable Image / Release Source]
            │
            ├─ 只读上游发行内容（可来自镜像或只读挂载）
            │
[Private Instance Volume]
            ├─ 依赖
            ├─ 运行时缓存
            ├─ 本地可变代码/工作副本
            └─ Agent 自演化内容

[External Tool Volume]
            │
            ├─ 后续添加的新Agent工具
[Explicit External Mounts]
            ├─ 用户文档
            ├─ 业务数据
            └─ App 间共享数据
            │
[Ephemeral Temp]
            └─ 临时文件、临时缓存、会话级中间结果
```

### 6.2 新的状态定义

从系统角度，应用状态被划分为两大类：

1. **私有运行状态**  
   必须落在实例卷中，只属于当前 App 实例。

2. **外部业务/共享状态**  
   必须通过显式挂载进入容器，不能隐式放在实例卷中作为长期业务事实来源。

换言之：

- 实例卷表达“App 自己的私有、可变、可重置层”；
- 外部挂载表达“系统明确授权给 App 访问的外部数据边界”。

### 6.3 镜像分层模型

镜像层面引入工作/工匠两级分层。文件系统上使用继承关系表达，运行角色上保持独立：

```text
[Base Image]
    └─ ca-certs / Deno / uv / 最小系统库（locale 用 glibc 自带的 C.UTF-8；
       字体随 ext-core 的 LibreOffice，不装进镜像）
            │
            ▼
[Worker Image]（默认运行镜像，paios/aios）
    └─ 预置 CLI 工具集：§6.4 表 B 的清单（ffmpeg、ImageMagick、
       poppler、tesseract、LibreOffice headless、字体、git、jq …）
    └─ Python 3.12 + uv、Node LTS、Deno：胶水与 ScriptHost 依赖，
       不在镜像内装系统包
            │（仅当用户显式启用工匠能力时继续向上）
            ▼
[Crafter Image]（可选，默认关闭）
    └─ 完整编译工具链（gcc/clang/cmake/pkg-config）
    └─ 多版本 Python + 完整 dev headers
    └─ Rust / Go / Node 等额外语言工具链
    └─ 工作镜像环境模拟器（用于验证工具包在 Worker 中可运行）
            │
            ▼
[External Tool Volume]（独立交付物，非镜像）
    └─ 挂到 /opt/buckyos/tools；今天由 publish/exttool/ 的 seed 镜像
       按镜像 id 播种一次（pandoc 已是 ext-core 的一部分，§6.4 表 B；
       可选 FreeCAD、uv/deno 预热缓存见表 C）
    └─ 目标：扩展包体系——系统管理员按 Zone 勾选扩展包（pikg，
       app_type = ext_tools，包间有依赖），node_daemon 在每个节点
       reconcile 到节点级卷 buckyos-tools；ext-core 是第一个包
       （notepads/opendan-exttools-cross-platform-todo.md §3.9）
```

要点：

1. 工作镜像是所有 App/Agent 的默认运行环境，必须保持精简、启动快、失败面小。
2. 工匠镜像是工作镜像的文件系统超集，但**不作为默认运行环境**；它只在用户显式开启“打造新兵器”能力时，为工匠 Agent 启动。
3. 工匠镜像的产物是独立的工具包，不是“工匠镜像本身替代工作镜像”。工具包加载回工作镜像后，工作层 Agent 才能使用新能力。
4. 工匠镜像必须具备“模拟工作镜像环境”的能力，以便在交付前验证产物能在干净的工作镜像里运行，避免构建环境与运行环境之间的隐式依赖泄漏。
5. 体积大、但只有部分任务用到的 CLI（目前是 pandoc）以自包含工具包的形式随 External Tool Volume 发布（`/opt/buckyos/tools/bin/` 在 PATH 上），不进工作镜像。External Tool Volume 不可用时 Worker 照常启动，只是缺这些工具（node_daemon 记 error 日志）。ExtTools TODO T2 之后整组 `ext-core` 命令都这样交付：容器节点的 `buckyos-tools` 卷与原生的 `$BUCKYOS_ROOT/tools/` 用同一份 payload 字节（§6.4 表 B）。
6. Agent 看到的工具分三层（owner 2026-11-05 定）：**核心**（Agent 标准命令及其运行依赖，随系统升级、不能独立升级）、**扩展**（zone-owner 装的扩展包，可独立升级，装在哪台机器上对该机器所有 Agent 生效）、**Agent 自装**（在自己的实例卷里，删掉不伤核心）。工作镜像预置的 CLI 工具集在扩展包体系落地后就是 `ext-core` 的内容；T2 之后工作镜像不再 apt 装这组命令，容器也从 `ext-core` payload 取（§6.4 表 B）。`ext-core` 1.2.0 起 LibreOffice headless 与字体也在其中：`build_aios` 的 `RUNTIME_PACKAGES` 只剩 `bash`、`ca-certificates`、`rsync`，不装 `locales`（`LANG=C.UTF-8`）。另外装 TigerVNC 的 `Xvnc`（`tigervnc-standalone-server`，2026-11-16 owner 确认）：Agent 浏览器有窗口地跑在它上面（[Agent Browser Protocol](<../opendan/protocol/Agent Browser Protocol.md>) §1、§6）。它的包经 `libGL` 拉进 Mesa 和 LLVM、为 `vncserver` 包装脚本拉进 Perl，`Xvnc` 本身都不用：`build_aios` 先用 `dpkg-deb` 造一个占位包 `buckyos-xvnc-shim`（`Provides: libglx-mesa0, libfile-readbackwards-perl, perl`），和它一起装，镜像只多约 17 MB（不用占位包约 290 MB），`apt-get check` 保持一致。Ubuntu 24.04 的版本是 1.13.1。它不是扩展工具：显示器是浏览器运行环境的一部分，跟着工作镜像走。

### 6.4 官方发布的基线与扩展工具清单（运维事实来源）

**本节是“官方发布的 Agent 可用命令”的唯一事实来源，也是每个官方扩展包内容的唯一事实来源。** 规则：

- 每条命令必须写明**支持的场景**（为什么要装、哪些 skill / App 用）。没有场景的命令不进官方清单；去掉一条命令要先列出受影响的场景并更新本表。
- **机制优先于清单（owner 2026-11-06）**：扩展包体系与 `ext-core` 的发行、钉版、种子流程先建好（ExtTools TODO §3.10）；首版 `ext-core` 的清单可以宽，实现需要的工具都可以先放进 `ext-core`，但**每一条都必须先写进表 B**。后续调整清单走 `ext-core` 升版与 pikg 更新，不走代码特例。
- 代码与构建脚本必须与本表一致，由测试守：`baseline::STANDARD_TOOLS` ↔ `src/tools/buckyos-agent/commands/*.ts`（已有）；表 B ↔ `ext-manifest.json` 的 `provides`、表 B 的来源列 ↔ `publish/exttool/ext-core/build.sh` 的锁定清单（ExtTools TODO T2b 加脚本检查）。改任一处先改本表。
- 新场景需要的新命令走扩展包（ExtTools TODO §3.9），不往核心层加，也不单独往工作镜像加；工作镜像里的 Agent 可用命令只随 `ext-core` 与表 C 的包变。
- 版本锁在各自构建脚本顶部：`build_aios` 的 `NODE_VERSION`、`DENO_VERSION`（核心层自己钉死的 Deno）；`publish/exttool/ext-core/build.sh` 顶部的官方归档版本，SHA256 在同目录 `sources.sha256`；conda-forge 那组由同目录 `conda-env.yml` 声明、`conda-lock.yml` 锁定。
- 非官方来源（Agent 自装、用户在 host 上自备、第三方扩展包）不在本表。系统不登记、不探测任何一层有哪些命令（2026-12-10 起去掉了环境基线和 `tools_check`）：命令在不在，用的时候才知道。要人工确认时用诊断命令 `xagent runtime check <id> --commands …`，结果里的 `provided_by` 区分 `buckyos_root`、`exttools`、`agent`、`system` 等，不存记录（[OpenDAN Agent-Session-Runtime](../opendan/OpenDAN%20Agent-Session-Runtime.md) §5.2）。

**表 A：核心层（`baseline::STANDARD_TOOLS`，33 条）** 随系统发布，三种形态（容器、Desktop Lite、node-daemon host）都必须有；依赖的 Deno、TS 源码与 SDK 由 launcher 钉在 `$BUCKYOS_ROOT` 下的绝对路径，不走 PATH。

| 命令 | 是什么 | 支持的场景（为什么要装） |
| --- | --- | --- |
| `agent_tool` | Session 工具的实现载体（shell / read / write / xllm / 媒体理解等） | 所有 Session；`llm_understand_media` 是它的入口别名 |
| `xagent`、`agent-session`（别名） | Session 对宿主 Agent State 的控制面：create-worksession、todo、copy、run、skill、goal、notify、task、recall、runtime… | `ui_core` 与 work / plan / goal 的全部行为；只在私有 runtime 的 Session 里使用 |
| `buckyos` | BuckyOS CLI：system / system-config / app / log / task / executor / share / aiws / pikg / skill | `buckyos_admin`、`share`、`aiworkspace_run`、`aiworkspace_template_dev`、`opendan_agent_dev`、`buckyos_app_dev`、`buckyos_dev_release` |
| `aicc-tool` | AICC 任务的底层 CLI | 媒体命令与 `xllm` 的共同依赖 |
| `ai_provider`、`ai_provider_test`、`ai_quota` | 模型 / provider 发现、连通测试、额度 | `aigc_*` 选 provider；`xllm`；“Zone 有没有视频模型”这类判断的证据来源 |
| `ask_user` | 经 notify 向用户提问 | work / goal 需要人答时 |
| `import_office`、`import_table` | 把 Office 文档 / 表格导入为对象 | 文档与数据导入、知识整理 |
| `materialize_resource` | 把对象 / URL 物化成本地文件 | 任何要把 `obj://`、附件落成文件再加工的步骤 |
| `site` | 用户的 Spider 库（HomeStation 的桶 `user/homestation/<user>/spider`）：来源包的试跑 / 安装 / 同步并送进 HomeStation、花园的授权与本机预览、HomeStation 的筛选规则与来源状态、升级请求、阅读汇总；`site sync`、`site reading --compact`、`site hs-sources` 也是 Goal 作业跑的程序 | `reading_sources`、`garden_build`、goal skill `spider_ops`、`inbox_scan`、`browser`（[Spider Library Protocol](../opendan/protocol/Personal%20Site%20Protocol.md)）。解析用随命令分发的 `vendor/linkedom.mjs`，不联网下载；缩图用表 B 的 `magick`，没有时存原图；`needs` 为 `browser` / `login` 的来源要常驻浏览器 |
| `resume_aicc_task` | 续接异步 AICC 任务 | `aigc_*` 的长任务跟进 |
| `llm_understand_media` | 看图、读文档（PDF…）、听音视频，结果是文本 | `ui_core` 的媒体理解；`aigc_image` 的结果检查 |
| `caption_image`、`detect_image`、`segment_image`、`ocr_image` | 图像理解：描述、检测、分割、OCR（走 Zone 模型） | 图像类任务的理解步骤；`ocr_image` 是 OCR 的主路径 |
| `gen_image`、`edit_image`、`inpaint_image`、`upscale_image`、`remove_bg` | 图像生成与编辑（走 Zone 模型） | `aigc_image` |
| `gen_video`、`edit_video`、`extend_video`、`upscale_video` | 视频生成与编辑（走 Zone 模型） | `aigc_video`；本地剪辑 / 合成另需表 B 的 ffmpeg |
| `gen_music`、`text_to_speech`、`speech_to_text`、`enhance_audio` | 音频生成、TTS、ASR、增强（走 Zone 模型） | `aigc_audio`；本地转码 / 拼接另需表 B 的 ffmpeg |

**表 B：`ext-core` 扩展包（`publish/exttool/ext-core/ext-manifest.json`，27 条命令）**

`ext-core` 是扩展包目录里的第一个包，五个平台（`linux-x86_64`、`linux-aarch64`、`darwin-arm64`、`darwin-x86_64`、`windows-x86_64`）各一个自包含 payload；装到 `$BUCKYOS_ROOT/tools/`，三种形态一套（容器节点是 `buckyos-tools` 卷）。发行、钉版与种子见 ExtTools TODO §3.10。工作镜像不再 apt 装这组命令，容器与原生一样从 `ext-core` payload 得到它们。

来源列的含义（owner 2026-11-06 裁决）：**官方** = 上游官方发布的归档，`build.sh` 逐工具下载并固定版本与 SHA256，落 `store/ext-core/<tool>/`；**conda-forge** = 没有官方二进制（或某个平台没有）的工具，统一装进一个 conda-forge 前缀 `store/ext-core/conda/`，由 `conda-lock.yml` 锁版本与来源；ELF / Mach-O 的 rpath 本来就相对于自身，数据目录由 launcher 用环境变量指过去（T0 实测，不需要 conda-pack 的安装后重写，见 ExtTools TODO §4.2）。`bin/` 里的 launcher 只指向 `store/` 内的文件和包的在线项（`tools/online/<id>/`，见下文“在线项”），**不回退到 PATH**（缺就退 127），这样命令的行为不受机器环境影响。

| 命令 | 工具 / 版本锁 | linux x86_64 / aarch64 | macOS arm64 / x86_64 | windows x86_64 | 支持的场景（为什么要装） |
| --- | --- | --- | --- | --- | --- |
| `ffmpeg`、`ffprobe` | ffmpeg，`conda-lock.yml`（conda-forge 的构建没有 libzimg，没有 `zscale` 滤镜）。字体经 fontconfig（见 `soffice` 一行）：`subtitles`（libass）缺字时按字回退，中文落到 Noto Sans CJK SC；`drawtext` 不回退，画中文要写 `font=Noto Sans CJK SC` 或 `fontfile=` | conda-forge | conda-forge | conda-forge | `aigc_audio` / `aigc_video` 的转码、剪辑、拼接、抽帧、媒体信息检查；workflow 媒体工具基线 |
| `magick`、`convert`、`identify`、`compare` | ImageMagick 7，`conda-lock.yml`。`convert / identify / compare` 是兼容入口：IM7 自带旧名时直接用，否则 launcher 映射到 `magick <子命令>`。不写 `-font` 时用它自己字体表里的默认字体，不经 fontconfig 回退：`label:` / `caption:` 画中文要写 `-font Noto-Sans-CJK-SC`（`magick -list font` 列出可用的名字），`pango:` 经 fontconfig 回退，不用写 | conda-forge | conda-forge | conda-forge | `aigc_image` / `aigc_video` 的本地图像检查与加工。随本表统一到 IM7（原 ExtTools TODO T0 的 IM6 / IM7 待决项按此关闭） |
| `pdftotext`、`pdftoppm`、`pdfinfo` | poppler ≥ 22.0，`conda-lock.yml` | conda-forge | conda-forge | conda-forge | 媒体工具基线（[design/workflow/media tool baseline.md](../workflow/media%20tool%20baseline.md)）：workflow `media.pdf` / `media.document` 的 PDF 文本 / 页图提取；`import_office` 后加工 |
| `tesseract`（含常用语言数据） | tesseract，`conda-lock.yml`（conda-forge 带全部 126 种语言，tessdata_fast；构建时保留 28 种加 `osd`：系统界面语言 `chi_sim`、`chi_tra`、`eng`、`spa`、`fra`、`deu`、`kor`、`jpn`、`rus`，竖排 `chi_sim_vert`、`chi_tra_vert`、`jpn_vert`、`kor_vert`，其他常用 `por`、`ita`、`nld`、`pol`、`tur`、`ukr`、`ara`、`fas`、`heb`、`hin`、`ben`、`tha`、`vie`、`ind`、`msa`；保留清单在 `build.sh`，`smoke/tesseract.*` 逐个检查） | conda-forge | conda-forge | conda-forge | workflow 媒体基线：`media.ocr_pages` 为文字层缺失或乱码的 PDF 页重新识别（[media tool baseline.md](../workflow/media%20tool%20baseline.md)）；Agent 本地 OCR |
| `pandoc` | 3.12.1，`build.sh` | 官方 | 官方 | 官方 | 文档格式转换（docx / md / html / pdf 互转）：`import_office` 的后加工、文档类产出 |
| `soffice` | LibreOffice 官方发布版 26.8.2，`build.sh`。只取无界面转换要用的子集：core、ure、writer、calc、impress、draw、math、graphicfilter、xsltfilter 和它自带的字体；pyuno、内置 Python、Java 类、帮助、图库、图标主题、扩展、词典、数据库驱动、GUI 媒体后端都不要。另带 Noto Sans / Serif CJK 的常规体和粗体（OTC，`Sans2.004` / `Serif2.003`），五个平台同一套，放在 LibreOffice 自己的字体目录。版本在 `build.sh` 顶部，SHA256 在 `sources.sha256` | 官方 deb 包解包（`build.sh` 自己读 `ar`，不需要 dpkg）。官方构建从系统取的库（cairo、cups、dbus、fontconfig、freetype、glib、NSS / NSPR、X11 一族、Kerberos、avahi、libstdc++）全部来自同一个 conda-forge 前缀，其中只有 `avahi` 是为它新加的（`conda-env.yml`）；launcher 把 `LD_LIBRARY_PATH` 设成 LibreOffice 自己的 `program/` 加前缀的 `lib/`，`FONTCONFIG_FILE`、`FONTCONFIG_PATH` 指向前缀的配置（后者让 `fonts.conf` 找得到它的 `conf.d`；`ext-core` 里用 fontconfig 的命令都这样设，1.3.1 起）。前缀配置看得见的字体是包里的（前缀的 `fonts/`，加上 `conf.d` 加进来的 LibreOffice 字体目录，含 Noto CJK；1.3.3 起还有字体包 `ext-fonts` 已经下载的字体，见下文“字体包”）和机器上用户、系统的字体目录（XDG 的 `~/.local/share/fonts`、`/usr/local/share/fonts`、`/usr/share/fonts`，以及 `~/.fonts`）：机器上装了文档点名的字体就用它，没写字体或点名的字体机器上没有时，中日韩文字回退到简体字形（Noto Sans / Serif CJK SC）。环境里没有 UTF-8 locale 时 launcher 设 `LC_ALL=C.UTF-8`。**要求 glibc ≥ 2.34**（`ext-core` 其余命令是 2.28）：Debian 11、RHEL 8 这一代上 `smoke/soffice.sh` 不过，整个包装不上 | 官方 dmg 里的 LibreOffice.app（`hdiutil`，只能在 Mac 上构建），arm64 和 x86_64 分开；launcher 指向 `Contents/MacOS/soffice` | 官方 msi 解包：在 Windows 上用 `msiexec /a` 做管理安装，在其它系统上用 `msiextract`（msitools）；msi 里装进系统字体目录的字体改放到 `share\fonts\truetype`；launcher 指向 `program\soffice.com` | Preview 管线：把 Office / ODF / WPS 文档转成 PDF，把 xls / ods 等旧表格转成 xlsx。workflow 媒体基线 `media.to_pdf`。`import_office` 的原样模式和不可解析对象的栅格化。字体集算在转换指纹里（`env/fonts`），所以各平台带同一套 |
| `python3` | python-build-standalone `install_only` 3.12.x，`build.sh` | 官方（astral） | 官方（astral） | 官方（astral） | ScriptHost Python App 的依赖安装；Agent 临时脚本。项目解释器由 uv 管，这份只是保证 `python3` 存在 |
| `uv` | `build.sh` | 官方 | 官方 | 官方 | Python 项目与解释器管理；`UV_CACHE_DIR` 等指到 Agent 缓存（ExtTools TODO §3.6） |
| `node`、`npm`、`npx` | Node LTS，`build.sh`（与 `build_aios` 的 `NODE_VERSION` 同一个数） | 官方 | 官方 | 官方 | ScriptHost / aiws 项目构建；`buckyos_app_dev` 的 web 包 |
| `deno` | `build.sh`（与 `build_aios` 的 `DENO_VERSION` 同一个数） | 官方 | 官方 | 官方 | ScriptHost TS、aiworkspace 程序宿主、`aiworkspace_run` 的 JSON 处理。核心命令用的是自己钉死的那份 Deno，不是它 |
| `chromium` | Chrome for Testing 159.0.8154.6：`playwright-core` 1.65.1 配的那一版（Playwright 的 revision 1255）。**在线项**（清单的 `online`），不在 payload 里：包装好以后节点联网从 Google 的官方地址下载一次（zip 约 200 MiB），按 Playwright 的浏览器目录布局放在 `$BUCKYOS_ROOT/tools/online/chromium/chromium-1255/`，会话环境里 `PLAYWRIGHT_BROWSERS_PATH` 指到 `tools/online/chromium`。还没下好时，`chromium` 第一次被用到就经 `buckyos ext-tools ensure ext-core chromium` 请求下载并等待（进度在 stderr），仍然没有（下载失败）才退 127 并说明；见下文“在线项”的触发。只有完整构建，没有 headless shell，所以 Playwright 测试要写 `channel: 'chromium'`。五个平台都无头运行。版本在 `build.sh` 顶部，各平台的地址、SHA256、大小在清单里；`sources.sha256` 钉的是同一批归档，构建时下来对着包里的库检查一遍，不进包 | 官方 zip，节点下载。官方构建从系统取的库（X11 一族、NSS / NSPR、glib、cairo、pango、cups、dbus、alsa、atk、at-spi、gbm）全部来自包里的 conda-forge 前缀，其中只有 `libgbm` 是为它新加的（`conda-env.yml`）。Playwright 直接执行 `chrome-linux64/chrome`（aarch64 是 `chrome-linux-arm64/chrome`），不经过 `bin/`，所以下载后这个名字换成 payload 的 `online/chromium/` 里带的 sh 脚本，归档里的真二进制改名 `chrome-bin`：脚本按自己的位置找到 `tools/store/ext-core/conda`，把 `LD_LIBRARY_PATH` 设成前缀的 `lib/`，`FONTCONFIG_FILE`、`FONTCONFIG_PATH` 都没设时指向前缀的配置，再执行旁边的 `chrome-bin`。字体是前缀配置看得见的那些（见 `soffice` 一行），包括 LibreOffice 的字体目录（含 Noto CJK）。以 root 运行或在容器里要带 `--no-sandbox` | 官方 zip 里的 `Google Chrome for Testing.app`，节点下载，解包时保留归档里的符号链接和权限位；arm64 和 x86_64 分开；launcher 指向 `Contents/MacOS/Google Chrome for Testing` | 官方 zip，节点下载；launcher 指向 `chrome-win64\chrome.exe`。`chrome.exe` 是 GUI 程序，`--version` 由 launcher 自己回答 | Agent Service 的常驻浏览器（「Agent 浏览器」）；Agent 在私有 runtime 里跑 Playwright 测试，不用自己装浏览器和系统库；系统渲染 |
| `agent-browser` | 随包脚本 `browser/agent-browser.mjs`（源码在 `publish/exttool/ext-core/browser/`），跑在 ext-core 的 node 上，用随包的 `playwright-core` 1.65.1（npm 发布包，`build.sh`，放在 `store/ext-core/playwright/node_modules/`）。它连的是 Agent Service 的常驻浏览器：浏览器（在线项 `chromium`）还没下好时，第一个要用浏览器的子命令经服务的 `browser.ensure` 请求下载并等待，每 10 秒在 stderr 打一行进度，下载失败时退出码 3；`version`、`env` 不受影响 | 随包脚本 | 随包脚本 | 随包脚本 | Agent 操作自己的常驻浏览器：跑 Playwright 脚本、读页面、截图、请用户接手。`agent-browser env` 给用别的 Playwright 版本的项目打印要设的环境变量 |
| `page-render` | 随包脚本 `browser/page-render.mjs`，同上。自己起一个浏览器，所以要在线项 `chromium`：还没下好时先经 `buckyos ext-tools ensure ext-core chromium` 请求并等待，仍然没有时退出码 6；`--version` 不受影响 | 随包脚本 | 随包脚本 | 随包脚本 | 系统渲染：把一个页面输出成 PDF 或 PNG（workflow 的 `media.page_to_pdf`、`media.page_snapshot`） |
| `git` | `conda-lock.yml`；Windows 用 MinGit | conda-forge | conda-forge（**不回退** `/usr/bin/git`：它是 Xcode CLT 垫片，会弹安装对话框） | 官方 MinGit | `buckyos_app_dev`、`opendan_agent_dev`、`buckyos_dev_release` 的源码操作 |
| `curl` | `conda-lock.yml` | conda-forge | conda-forge | conda-forge | 下载；Agent 脚本的 HTTP 调用 |
| `jq` | `build.sh` | 官方 | 官方 | 官方 | JSON 提取（`aiworkspace_run` 示例、skill 脚本） |
| `tree` | `conda-lock.yml`；win-64 没有包，也没有官方二进制，用随包的 `windows/tree.py`（`-a -d -L`，同样的输出格式） | conda-forge | conda-forge | 随包脚本（跑在 ext-core 的 python 上） | 目录查看 |
| `unzip` | `conda-lock.yml`；win-64 没有包，用 busybox-w32 官方单文件（`build.sh`） | conda-forge | conda-forge | 官方（busybox-w32） | 归档解压 |
| `xz` | `conda-lock.yml` | conda-forge | conda-forge | conda-forge | 归档压缩 / 解压 |

`git`、`curl`、`tree`、`unzip`、`xz` 这组辅助命令在五个平台都随 `ext-core` 带，launcher 不依赖系统同名命令（owner 2026-11-06 确认；macOS 的系统 `git` 是 Xcode CLT 垫片，会弹安装对话框）。锁定清单与构建脚本都在 `publish/exttool/ext-core/`：`build.sh` 管官方归档，`conda-lock.yml` 管 conda-forge 那组。

`bash`、`rsync` 是 Linux 特有，仍由 `build_aios` 的 `RUNTIME_PACKAGES` 进工作镜像，不在 `ext-core`，也不要求 macOS / Windows 提供。`Xvnc` 同样只在 Linux 的工作镜像里（§6.3）。

**owner 2026-11-10 定：工作镜像里的工具都来自 `ext-core`。** LibreOffice 进了工作镜像，就属于核心扩展工具：`soffice` 命令一定可用，各环境的区别只是调用方式不同（容器从工具卷取，宿主从 `$BUCKYOS_ROOT/tools` 取）。所以原来规划的 `ext-office` 并入 `ext-core`，也就是上表的 `soffice`（`ext-core` 1.2.0）。`build_aios` 里原来那组 apt 包（`libreoffice-{core,writer,impress,calc}-nogui`、四个字体包、`locales`）已删除。

**owner 2026-11-14 定：浏览器也进 `ext-core`**（1.3.0），不另立扩展包。一份 Chromium（Chrome for Testing）加配套的 `playwright-core`，装好后是两个用途：Playwright 测试环境和 Agent 的常驻浏览器。2026-11-15 改为：Chromium 是 `ext-core` 的在线项，不在包里，节点装好包以后从 Google 的官方地址下载；`playwright-core`、启动器和脚本仍随包。

**在线项（owner 2026-11-15 定）**

扩展包的清单可以声明“在线项”（`ext-manifest.json` 的 `online`）：包里只写它是什么、从哪里下，节点在包装好以后自己从上游下载。它不进 payload、不进种子、不进离线包、不经过 Repo，我们不分发它。现在的在线项是 `ext-core` 的 `chromium`（Chrome for Testing）和字体包 `ext-fonts` 的各个字体（下文“字体包”）；还有哪些东西可以在线化另行讨论。

- **清单字段**：`online[]` 的每一项有 `id`、`version`、`desc`、`license`、`auto` 和按平台的 `platforms`（`url`、`sha256`、`size_bytes`、`format`、`into`、`rename`、`overlay`）；`provides` 的命令用 `needs` 列出它离不开的在线项。下载地址只写上游的官方 https 地址，不配镜像，也没有可以覆盖的下载源。没有某个平台的条目，就是这个平台上没有它，`needs` 它的命令在这个平台上不可用。字段规则和例子见 [PIKG 格式 §5.1](../pikg/format.md)。
- **节点上的布局**：`$BUCKYOS_ROOT/tools/online/<id>/` 是解出来的内容，`tools/online/<id>.json` 是记录，都在包的版本目录之外；容器里是 `/opt/buckyos/tools/online/<id>/`。包升级时在线项的版本和归档没变就不重新下载。目录对所有账号可进入，文件对所有账号可读，原来可执行的对所有账号可执行，不随节点进程的 umask 变：容器里的 Agent 和降权的系统渲染是别的账号。
- **记录** `tools/online/<id>.json`（schema `buckyos.ext_tools.online/1`）：`id`、`version`、`package`、`platform`、`sha256`、`state`（`downloading | ready | failed`）、`size_bytes`、`downloaded_bytes`、`error`（失败时的一句原因）、`updated_at_ms`、`request_ms`（这次下载回应的手工请求，0 是没有人要求的自动那次）。没有记录就是从来没有下载过（`missing`）。记录每次都是写临时文件再改名，读的一方读不到半截。用的一方这样判断可用：`state` 是 `ready` 并且目录在。
- **overlay 跟着包走**：包每次激活（新装、升级、回退、修复）时，在线项已经在、版本和归档都没变的，把这个包的 overlay 重新盖一遍，不重新下载归档；overlay 里的文件逐个换名替换，不在 overlay 里的文件不动。这样 overlay 里的脚本改了，随包升级就到节点。所以同一个 `version` 下 `into`、`rename` 不能改：归档怎么放变了，就要换 `version`。overlay 里只能有普通文件和目录。
- **包怎么找在线项**：launcher 装好以后在 `tools/bin/`，在线项在它上一层的 `online/<id>/`。payload 在安装检查时位于 `tools/staging/<名字>/`（launcher 在 `tools/staging/<名字>/bin/`），激活以后的版本目录是 `tools/versions/<包>/<目录>/`，`tools/store/<包>` 是指向 `tools/versions/<包>/<目录>/store/<包>` 的链接。这些目录名和层数是引擎给包的约定（`ext-core` 的 launcher 和 `browser/runtime.mjs` 按它从 staging 和版本目录里找到 `tools/online/chromium`），改它们要连同各个包一起改。
- **已经有一份在用时**（包升级后在线项换了版本，或者手工要求重新下载）：新的先完整下到 `tools/staging/`，校验、解包、改名、盖上 overlay 都做完，才和在用的目录换名，旧目录随后删掉。这期间记录一直是 `ready`，正在进行的那次下载记在记录的 `next` 里（`version`、`sha256`、`state`、`size_bytes`、`downloaded_bytes`、`error`、`updated_at_ms`），所以不可用的时间只有换名那一下。下载没成功：在用的就是包要的版本时它继续 `ready`，原因留在 `next.error`；在用的是旧版本时记录变成 `failed`（包要的版本不在这台机器上），旧目录留在原地，等下一次成功的下载换掉。
- **下载**：HTTPS GET，流式写盘，边下边算 SHA256。连接 30 秒、连续 60 秒收不到数据、总共 2 小时算超时；重定向只跟 https；收到的比清单写的大就中断。SHA256 不对、解包失败、任何一步出错，都不留半截目录，也不留下载的归档。进度每秒写进记录一次，报给 Zone 是每 1% 一次。
- **触发**（2026-12-10 起加上用时请求和连续失败的间隔，[用前不检查工具 TODO](../../notepads/opendan-skill-tools-no-precheck-todo.md) §2.5）：
  - **自动**只有一次。包在、在线项 `auto`、这个版本从来没有试过（没有记录，或者记录是别的版本）时下载。失败就停在 `failed`，不再自动重试，节点重启也不重试；节点在下载中途停了，重启后记成失败（`the node stopped during the download`）。
  - **用时请求**：用到在线项的一方发现它没 `ready`，就请求一次并等待。规则是共用原语 `ensure_online_items`（`src/kernel/buckyos-api/src/ext_tools_install/ensure.rs`；websdk 的 `buckyos ext-tools ensure <包> <在线项> [--root <工具根>]` 照同样的规则）：`ready` 就用；`downloading` 就等；`missing` / `failed` 而且没有比记录更新的未答请求时请求一次；每 2 秒看一次记录，进度取 `downloaded_bytes / size_bytes`；请求 300 秒没人应答算失败。一次使用最多请求一次，答复它的那次结果就是这次使用的结果。现在的用方：`ext-core` 的 `chromium` launcher 和 `page-render`、Agent Service 的 `browser.ensure`（`agent-browser`）、workflow 的 `media.page_to_pdf` / `media.page_snapshot`（`page-render` 在没有网络的隔离进程里请求不了，由步骤代为请求，见 [media tool baseline §3.2](../workflow/media%20tool%20baseline.md)）、node_daemon 的本地模型运行时。原语自己不下载。
  - **手工**：在 Desktop “设置 > 扩展工具”或 Agent 浏览器的下载面板里点下载 / 重试，或者用 `buckyos ext-tools download <包> <在线项> [--node <节点>]`。
  - **请求怎么发**：都经 control-panel 的 `ext_tools.download {id, item, node?}`。谁先用到谁发起，Zone 里任何已登录的身份（用户、Agent、服务）都可以调，不按包的风险等级要 owner 密码；只能请求节点上已装的包声明过的在线项，请求装不了新包。它给指定的节点、或每个有这个在线项的节点写一条 `nodes/<node>/ext_tools_online/<item>`（`{package, request_ms, by}`）；节点的 reconciler 看到 `request_ms` 比记录里回应过的新，就再下载一次，不管上一次是什么结果，已经 `ready` 的也重新下载并整体换掉。
  - **连续失败的间隔**：reconciler 在内存里按“工具根 × 在线项”计连续失败的次数。第一次失败后，下一个请求立即重下；连续失败 n 次（n ≥ 2）后，距上次失败不足 min(2^(n−2) 分钟, 30 分钟) 的请求不下载，直接答复：记录的 `request_ms` 更新为这个请求，`state` 仍是 `failed`，`error` 后面加上 `(failed n times in a row; the node tries again after HH:MM UTC)`。下载成功后清零，node_daemon 重启也清零；手工下载同样受这条规则约束，自动的那一次不算请求。计数不进记录，记录格式不变。
  - 下载在 reconciler 之外进行，不挡包的安装，也不挡节点启动。
  - `ext-core` 的 launcher、`page-render` 和 `agent-browser` 客户端的用时请求在 `ext-core` 1.3.7 起；更早的版本没下好时只报错（退 127 / 6 / 3）。launcher 和 `page-render` 经 `buckyos ext-tools ensure` 请求，节点上的 `buckyos` CLI 没有这个子命令时照旧报错退出。
- **包和命令的状态**：在线项没到 `ready` 不算包损坏，不触发修复。`needs` 它的命令记在 `tools/installs/<包>.json` 的 `waiting` 里（命令 → 还缺的在线项），`commands` 里它的版本是空串；在线项 `ready` 以后补探测、补记版本。这些命令的 smoke 在还等着的时候不跑；在线项已经在（比如包升级而在线项版本没变）时，安装检查照常跑它；要在节点上重跑，用引擎命令 `opendan ext-tools check --root <工具根> --id <包>`（跑的是 `tools/bin` 里的 launcher；Agent 一侧原来的 `xagent runtime ext-tools check` 已删，`buckyos ext-tools` 也没有这个子命令）。节点上报的 `nodes/<node>/ext_tools/<包>` 里，每个工具根（`targets.native`、`targets.container`）带 `online`（在线项 → `state`、`version`、`size_bytes`、`downloaded_bytes`、`error`、`updated_at_ms`，`state` 多一个 `missing`）和 `waiting`，整个节点另有一份 `online`（各工具根里离 `ready` 最远的那个）；control-panel 的 `ext_tools.status` 在 `packages[].nodes.<node>` 下原样带出。
- **移除**：包被移除，或者升级以后不再声明某个在线项，并且没有别的包声明它时，目录和记录一起清掉。
- **“Docker 在 VM 里”的节点**：容器用的工具卷有自己的一份在线项（Linux 平台的那份）。归档由 node_daemon 在宿主上下载，工作镜像里的引擎只做校验和解包（`opendan ext-tools online-begin | online-apply | online-fail`），那个容器仍然没有网络。`opendan ext-tools online-download --root <工具根> --item <在线项>` 是在一个工具根上手工完成整次下载的入口。
- **和离线包的关系**：离线包、安装器带的种子只有 payload。在线项要等节点能上网才有；没有网络的环境里 `needs` 它的命令一直是“等在线项”，用到时的下载请求如实失败（连续失败后按上面的间隔），包的其它命令不受影响。

**字体包 `ext-fonts`（owner 2026-11-16 定，[打印 TODO](../../notepads/aiws-print-pdf-export-todo.md) Q16、Q21、Q22、T11、T12）**

- **是什么。** 打印（导出可打印 PDF）用的、`ext-core` 默认字体以外的字体。包没有命令（`provides` 为空：清单校验允许只声明在线项的包，Rust 的 `ExtToolsManifest::validate` 和 websdk 的 `extToolsManifestErrors` 一致；没有 `bin/` 的包照常安装、移除）。每个字体族一个在线项（上游按字体族各自发布一个归档，一个在线项只有一个归档），`auto: false`，五个平台指向同一份归档。下载地址只用上游在 GitHub 上的官方发布；只收许可证允许嵌入 PDF 的字体（现在都是 SIL OFL 1.1，字体文件的 `fsType` 都是 0）；我们不分发。首批 8 个：Noto Sans / Serif Thai、Noto Sans / Serif Devanagari、Inter、Source Sans 3、Source Serif 4、JetBrains Mono。阿拉伯文、希伯来文不在包里：`ext-core` 的 LibreOffice 字体目录已经有 Noto Sans Arabic、Noto Naskh Arabic、Noto Sans Hebrew、Noto Serif Hebrew（常规体、粗体），它们是默认字体。清单、包里的文件和加字体的步骤见 `publish/exttool/ext-fonts/README.md`；打印用的字体目录是 `src/frame/aiworkspace/print/fonts.ts`（`DEFAULT_FONTS`、`PACK_FONTS`），由字体包的测试对着清单检查。
- **fontconfig 怎么看到。** 包里带 `store/ext-fonts/fonts.conf`，按在线项列出各自静态 TrueType 字体的目录（`../../../../../online/<在线项>/<目录>`）。`ext-core` 1.3.3 起在前缀配置的 `conf.d/64-ext-fonts.conf` 里用 `<include ignore_missing="yes">` 引入它，用 fontconfig 的命令（`soffice`、`page-render` 和 Agent 浏览器的 Chromium、ffmpeg 的字幕、ImageMagick 的 `pango:`）因此都看得到已经下载的字体；没下载的项目录不存在，没装字体包时什么都不发生。相对路径的解析实测过（`ext-core` 前缀里的 fontconfig 2.18.3）：`<dir prefix="relative">` 从所在文件的真实路径（`realpath`）算起；`<include>` 的相对名拼在 `FONTCONFIG_PATH` 后面交给内核，`..` 按目录的真实位置走。两种都不受中间 `store/<包>` 符号链接的影响，层数只取决于文件实际在哪。所以 `fonts.conf` 只写版本目录里的层数（`tools/versions/ext-fonts/<目录>/store/ext-fonts` 上五层）；`ext-core` 的引入写三个候选，对应它自己在版本目录（上八层）、`staging/`（上七层）和 payload 直接解成工具目录（CI 冒烟，上五层），只有一个存在。只在 Linux 上有效：macOS、Windows 上的 Chromium 用 CoreText / DirectWrite，不读 fontconfig，`ext-core` 的字体和字体包都看不到。
- **缓存。** Workflow 的 `media.page_to_pdf`、`media.page_snapshot`、`media.to_pdf` 的指纹在每次取的时候现读工具根，不等探测周期：`current.json` 里 `ext-core` 的版本和摘要（`env/ext-core`），`online/*.json` 里 `package` 是 `ext-fonts`、`state` 是 `ready` 且目录在的项（`env/ext-fonts`，`<在线项>@<版本>` 排序后用逗号连接）。宿主 `fc-list` 的摘要（`env/fonts`）照旧。下载一个字体以后不用重启 Workflow，同一份打印包再打印也不会命中之前用替代字体出的结果（[media tool baseline](../workflow/media%20tool%20baseline.md) §2）。
- **种子与发布。** 开发环境里 `src/tools/prepare_ext_tools.py` 每次都从 `publish/exttool/ext-fonts` 构建它，和 `ext-core` 写进同一个钉版清单（`ext-core` 这次没拿到也照写），node_daemon 和 `ext-core` 一起播种；exttool 种子镜像（`build_exttool`）也一样。发布走 `.github/workflows/ext-fonts.yml`（tag `ext-fonts-v<版本>`，R2 上是 `ext-tools/ext-fonts/<版本>/`），它的 PIKG 要用支持只有在线项的包的 websdk CLI 构建：`ext-core.yml`、`ext-fonts.yml`、`ext-model-loader.yml` 钉同一个 `buckyos` CLI 版本（`BUCKYOS_CLI`，要手工升），`SOURCE_DATE_EPOCH` 取提交时间，同一个提交打出同样的包；R2 上已有这个版本就失败，发布过的版本不覆盖。发行构建也钉它：`build-all.yml` 的 `resolve-ext-tools`（`.github/scripts/ext_tools.py resolve`）把 `ext-core`、`ext-fonts`、`ext-model-loader` 各按自己 `ext-manifest.json` 的版本写进同一个钉版清单 `bin/ext-tools/ext_tools.json`，哪个包的这个版本在 R2 上没有发布，main 的构建就失败，并说出包名和要跑的 workflow。所以先发布，再在 main 上提版本。

**表 C：其它官方扩展包与非包内容**

每个官方扩展包都是一个 pikg（`app_type = ext_tools`），各有自己的 `ext-manifest.json` 与本表的一张清单；新包先在这里登记场景与命令，再建工程。

| 包 / 内容 | 命令 | 状态 | 来源 / 版本 | 支持的场景（为什么要装） |
| --- | --- | --- | --- | --- |
| `ext-fonts` | 无，只有在线项（每个字体族一个） | 1.0.0。开发环境和 exttool 种子镜像随 `ext-core` 播种，发行构建把它和 `ext-core` 钉进同一个钉版清单；字体都不自动下载，要用时手工请求下载（谁可以请求见上文“在线项”的触发） | 包里只有清单、`store/ext-fonts/fonts.conf` 和说明；字体来自上游在 GitHub 上的发布（见上文“字体包”） | 打印：工作区把 `sans`、`serif`、`mono` 对应到字体包里的字体，打印对话框缺字体时引导去下载；`soffice` 的文档转换同样用得上 |
| `ext-cad`（规划） | `freecadcmd` | 规划中，默认不装。今天是 exttool 镜像的可选项：`FREECAD_APPIMAGE_URL_*` 为空时没有这个命令 | FreeCAD 官方 AppImage（Linux x86_64；aarch64 核）、dmg、7z | CAD 脚本化 |
| 工具卷的 `uv-cache`、`deno-cache` | 不是命令 | 随 `publish/exttool` seed 镜像预热，卷新建时复制一次；格式不允许包携带缓存（X3 定：留在 seed 镜像） | 随镜像 | ScriptHost 首启离线装依赖 |

**不在官方清单里、手册可能提到的**：`cargo`、`pnpm`、`docker`、`sha256sum`、编译工具链（`buckyos_dev_release`、`buckyos_app_dev` 的 Docker App）——属于工匠层或 Agent 自装，没有扩展包提供。

## 7. 核心需求

### 7.1 容器与卷的一致性需求

**R-1** 系统必须支持“容器可重建、实例卷持久化”的运行模型。  
**R-2** 应用重启、容器重建、镜像更新不应默认导致实例卷丢失。  
**R-3** 删除实例卷只应影响该 App 的私有运行状态，不得连带删除外部挂载中的用户数据与共享数据。  
**R-4** ScriptHost App 与 OpenDAN Agent App 必须接入统一的实例卷模型。  
**R-5** 纯二进制、完全无私有状态的 App 可以在后续通过声明方式选择不使用实例卷，但系统默认应支持实例卷能力。  

### 7.2 数据放置规则

#### 7.2.1 必须放入实例卷的内容

**R-6** 以下内容必须优先放入实例卷：

- Deno/uv/npm/pip 等运行时依赖与下载缓存
- 安装后需要复用的重要运行时缓存
- 应用在运行期修改后的本地代码/脚本/规则
- OpenDAN 的自演化提示词、流程规则、任务模板、局部工作副本
- 其他“每次重建都重新生成成本高，且只属于该 App”的内容

#### 7.2.2 不应放入实例卷的内容

**R-7** 以下内容不应只保存在实例卷中：

- 用户文档
- 业务核心数据
- 需要跨 App 共享的数据
- 用户预期长期保留且不应因“重置 App”而丢失的数据

**R-8** 若应用将某些运行期生成内容视为重要业务成果，则必须显式导出到外部数据目录，并在应用文档中说明其持久化策略；系统不保证实例卷重置后仍保留这些内容。

### 7.3 私有代码层与上游发行层的关系

**R-9** 系统必须把“上游发行内容”与“本地可变工作副本”分离。  
**R-10** 上游发行内容应保持只读与可校验语义。  
**R-11** 应用在运行期的自修改、自升级、自演化应落在实例卷中的私有可变层。  
**R-12** 不得再把“宿主机挂入的原始脚本目录只读”作为主要安全边界；真正边界应是“是否显式挂载了外部数据，以及挂载了什么权限”。  

### 7.4 升级、同步与合并需求

**R-13** 系统必须用文件级同步/合并机制替代对宿主机文件系统 COW 语义的依赖。通常是一个确定的容器启动脚本  
**R-14** OpenDAN 的本地演化内容与上游发版内容的处理，必须能够在 Windows、macOS、Linux 上保持一致语义。  
**R-15** 最低可行的升级策略应满足：

- 本地不存在的文件：从上游复制到实例卷
- 本地存在且未被本地修改的文件：可被新的上游版本覆盖/更新
- 本地已被本地修改的文件：默认保留本地版本，不被静默覆盖

**R-16** 系统应该记录必要的版本/哈希元数据，以支撑“是否发生本地修改”的判断。  
**R-17** 文件冲突处理策略至少要做到“可预测、可记录、可诊断”，不允许依赖平台相关的隐式文件系统行为。  

### 7.5 实例卷删除、重建与安全模式

**R-18** 删除实例卷必须被视为一种可预期的“重置 App 私有状态”操作，而不是单纯“清缓存”。  
**R-19** 删除实例卷后，应用应能回到接近原始发行状态，并允许重新构建依赖与本地工作副本。  
**R-20** 对于 OpenDAN 或脚本类 App，删除实例卷后丢失本地演化代码/自升级代码应被明确定义为系统特性，而不是异常。  
**R-21** 系统应该支持安全模式启动：启动时不加载原有实例卷，而是使用新的空卷或临时卷运行。  
**R-22** 安全模式应便于诊断“旧卷损坏/本地演化出错”与“应用本体损坏”之间的差异。  

### 7.6 App 间共享与边界控制

**R-23** 一个 App 的实例卷默认不得直接挂载给另一个 App 使用。  
**R-24** 如果 App1 需要向 App2 共享数据，必须通过系统认可的共享目录或外部挂载路径中转。  
**R-25** 系统应在概念与实现上区分“私有卷”与“共享目录”，避免语义混淆。  

### 7.7 权限与安全模型需求

**R-26** 默认权限模型必须继续坚持最小权限原则。  
**R-27** App/Agent 能访问哪些宿主机目录，必须由显式挂载决定，而不是由它是否拥有实例卷决定。  
**R-28** 默认安装配置下，Agent 不应自动拥有宿主机全盘访问权。  
**R-29** 若需要更大权限（例如访问更多宿主机目录、执行宿主机原生命令），必须通过显式挂载策略或显式桥接工具能力实现。  
**R-30** Agent 的权限扩展方式不得破坏统一 App 安全模型；“Agent 是特殊 App，而不是例外中的例外”必须成立。  

### 7.8 工匠镜像与工具包需求

工匠镜像不在本版本讨论。工具包的格式与分发已在扩展包体系里定下（pikg `app_type = ext_tools`、`ext-manifest.json` 的 `provides / requires / conflicts`、Zone 级期望状态、node_daemon reconciler），见 `notepads/opendan-exttools-cross-platform-todo.md` §3.9；工匠层落地时产出的就是这种包。

### 7.9 跨平台兼容需求

**R-45** 新架构必须在 Windows + Docker Desktop、macOS + Docker Desktop、Linux 原生/标准环境中提供一致的逻辑语义。  
**R-46** 新架构不得依赖宿主机文件系统的特定 COW/overlay/hardlink 语义作为核心正确性前提。  
**R-47** Desktop 与标准独立安装环境应共享同一套卷分类、重置语义、升级语义与挂载策略定义。  

### 7.10 配额、空间治理与可观测性

**R-48** 系统需要为实例卷提供基本的容量管理能力，至少包括：使用量可见、可清理、可重置。  
**R-49** 应用声明层面应支持定义或建议实例卷配额。  
**R-50** 卷压缩、卷去重、跨 App 共享缓存等高级能力可作为后续阶段，但本期至少要预留概念空间，不能阻塞后续扩展。  
**R-51** 工匠镜像的磁盘占用、构建历史、失败构建的临时产物清理，应纳入可观测与可治理范围，并与工作镜像的观测指标分开呈现。  

### 7.11 用户与开发者可感知语义

**R-52** 应用开发者必须能够清楚知道：不同目录放什么内容，会决定数据在“重启、升级、重置、安全模式”下的行为。  
**R-53** 系统必须提供明确文档，说明哪些目录属于：
- 上游发行内容
- 实例卷私有层
- 外部业务数据层
- 临时层

**R-54** 对终端用户而言，“重置 App”与“删除业务数据”必须是两个不同且可区分的操作。  
**R-55** 对终端用户而言，“启用/关闭打造新兵器能力（工匠镜像）”必须作为一个独立、显式、可见的开关存在，而不是隐藏在某个高级开发者选项里。  

## 8. 各类 App 的适配要求

### 8.1 ScriptHost App

ScriptHost App 是本次升级的重点适配对象，要求如下：

1. 脚本开发者仍然只需面向统一的 Linux 容器运行环境编写应用，不需要自行处理三平台差异。
2. TypeScript（Deno）与 Python（uv）等依赖安装结果必须默认进入实例卷。
3. 应用运行期若发生自升级、下载 loader、生成本地工作副本等行为，这些内容必须落在实例卷。
4. 宿主机上的原始发布脚本仍可保持只读与可校验，但运行期真正执行的可变副本允许位于实例卷。
5. 删除实例卷后，ScriptHost App 需要能够重新拉起，并重建依赖与工作副本。

### 8.2 OpenDAN Agent App

OpenDAN 必须被纳入统一 App 模型，而不是继续维持独立特例：

1. Agent 的提示词、角色描述、任务规则、流程脚本等，应区分“上游发行版本”与“本地演化副本”。
2. 本地演化副本必须落在实例卷。
3. 升级逻辑应采用文件级同步/合并，不再依赖文件系统级 COW。
4. Agent 默认仍运行在受限容器边界内，其可见目录与宿主机能力继续由挂载策略/桥接工具决定。
   例外：Agent Service 原生运行（Desktop Lite、或 zone owner 把 Agent 放到某节点的 `host` 上）时不使用工作镜像。2026-11-04 起 Agent 的**私有 runtime 永远存在**：原生运行时它就是 Agent Service 进程自己的环境（`connector: native`），必须拥有 `$BUCKYOS_ROOT` 布局；`host` 只是登记 id，经 Node Executor 以节点 `owner_agents` 的 profile 执行（`notepads/opendan-agent-runtime-lifecycle-todo.md` §0.3、`design/app_service/rust_app_loader.md` §9.3.1）。这种形态下 §6.4 表 B / 表 C 的工具由节点上原生安装的扩展包提供。
5. 删除实例卷后，Agent 应回退到更接近原始发行状态，这应被视为诊断与恢复能力的一部分。

### 8.3 传统二进制 App

对于原本就比较接近“镜像无状态 + 外部挂载”的纯二进制 App：

1. 若没有明显私有运行状态，可暂不强制写入大量实例数据。
2. 但框架层仍应支持为其创建实例卷，以便未来能力一致化。
3. 一旦应用引入插件、脚本、依赖缓存或本地可变规则，也应切换到统一实例卷模型。

### 8.4 工匠 Agent

不再本版本讨论

## 9. 推荐的逻辑目录划分

- BUCKYOS_ROOT=/opt/buckyos (固定)
- 环境变量契约:BUCKYOS_APP_ID, BUCKYOS_DATA_DIR, ...
- /tmp: tmpfs, 1GB, 容器销毁清空

### 代码层 (只读为主)
- /opt/buckyos/bin/$APP_ID/      # PKG_DIR, 建议视为只读,ScriptHost目录为可读写
  source: /mnt/buckyos/bin/$APP_ID/ (只读挂载)
  init: 首次启动 copy-on-init

### 工具层(节点工具卷 buckyos-tools,只读+可执行,Linux 上就是宿主的 $BUCKYOS_ROOT/tools)
- /opt/buckyos/tools/bin/        # 已启用扩展包的 launcher,入口脚本前置到 PATH;所有 App 看到同一组
- /opt/buckyos/tools/store/      # 扩展包当前版本的指针
- /opt/buckyos/tools/deno-cache/ # 预热缓存,容器首次启动时复制进实例卷
- /opt/buckyos/tools/uv-cache/   # 同上

### 数据层
- /opt/buckyos/data/home/$userid/.local/share/$appid/             # 本 App 结构化数据,noexec
- /mnt/self/                     # 当前 zone CYFS 根, noexec
- /mnt/$zone_id/                 # 其他 zone CYFS 视图(按授权)
- /mnt/$node_id/                 # 特定设备的host fs数据(按授权)

### Agent 工具层(继承 App 视图,增加 session 层)
- <agent_root>/sessions/$sessionid/.runtime/bin/    # Session Bin,宿主生成的 tombstone 和会话 helper,可执行
- <agent_root>/tools/                               # Agent Bin

PATH 顺序:Session Bin、Agent Bin、`/opt/buckyos/tools/bin`、`/opt/buckyos/bin/agent-tools`,见 [Agent RootFS](../opendan/Agent%20RootFS.md) §6。

### Agent Root (数据层，和App语义不同)
- /opt/buckyos/data/home/$userid/agents/$agentid/
  ├── sessions/$SESSION_ID/      # session 数据与交付物(含 .runtime/bin)
  ├── tools/                     # Agent Bin
  ├── memory/                    # 跨 session 记忆
  └── cmd_skills/ plan_skills/ goal_skills/  # 手册

### 权限矩阵
| 卷                      | 读 | 写 | 执行 |
|-------------------------|----|----|------|
| PKG_DIR                 | ✓  | ✓  | ✓    |
| tools/ (节点工具卷)      | ✓  | ✗  | ✓    |
| Agent RootFS(含 Session Bin、Agent Bin) | ✓ | ✓ | ✓ |
| data/                   | ✓  | ✓  | ✗    |
| /mnt/<zone>             | ✓  | ✓* | ✗    |

## 10. 迁移要求

不用考虑向前兼容


## 11. 开发者声明要求（最少信息）

为支撑统一框架，应用声明中至少应具备以下信息：

1. 是否需要实例卷：`required / optional / disabled`
2. 实例卷推荐配额
4. 哪些路径属于外部业务数据挂载
6. 重置实例卷会丢失哪些内容

## 12. 验收标准

满足以下条件时，可认为本次升级达到目标：

1. ScriptHost App 在普通重启时不再重复安装主要依赖。
2. ScriptHost App 的运行期自修改行为被限制在实例卷内，而不是散落在宿主机不可控目录中。
3. OpenDAN 不再依赖文件系统级 COW 即可完成“上游更新 + 本地演化”的共存。
4. Windows、macOS、Linux 三类环境下的语义一致，不依赖平台特定文件系统行为。
5. 不会有Symlink指向宿主机的文件
5. 删除实例卷后，应用可以回退到接近原始发行状态，且外部业务数据不受影响。
6. 系统能以安全模式启动应用，支持诊断“卷损坏/本地演化异常”类问题。
7. App 间共享数据仅通过显式共享目录完成，不直接共享私有实例卷。
8. Agent 与普通 App 使用统一的安全模型与容器管理框架。
9. 系统提供独立的工作镜像与工匠镜像；在默认安装配置下，只有工作镜像被拉取与启动，工匠镜像不被拉取也不被启动。
10. §6.4 的三张表与 `STANDARD_TOOLS`、`build_aios RUNTIME_PACKAGES`、`publish/exttool/` 一致，有测试或脚本检查守着；表里每条命令都有场景列。
11. 删掉 External Tool Volume 或任何扩展包后，表 A 的核心命令仍全部可用（核心不依赖扩展层）。



## 14. 结论

本次升级的本质，不是把容器变成“真正有状态”，而是把过去隐含、分散、跨平台脆弱的可变状态，收敛为一个明确的“应用实例私有层”；同时在镜像层引入“运行既有能力”与“打造新能力”的显式分层。

统一后的模型应满足以下原则：

- 镜像尽量无状态；
- 容器仍可重建；
- 私有可变状态进入实例卷；
- 业务/共享数据进入显式外部挂载；
- 升级与合并采用文件级策略；
- 权限扩大必须显式发生；
- Agent 与 App 必须回到统一安全模型；
- 工匠镜像不作为默认运行环境，也不作为交付物，它只生产独立可加载的工具包。

这将同时解决 ScriptHost 的依赖稳定性问题、OpenDAN 的自演化复杂度问题、Desktop/标准环境长期兼容与迁移问题，以及 Agent 自主扩展能力所带来的“依赖地狱”与“权限失控”风险，为后续的 App 生态与 Agent 生态统一奠定基础。