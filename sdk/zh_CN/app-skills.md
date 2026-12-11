# Skills

skill（手册）是写给 Agent 的纯文本说明：某类事该用哪些命令、怎样检查做成了、有哪些坑。本文带你从头做一个 skill 包：写 `SKILL.md`，在本地检查，打包成 `.pikg`，装到自己的 Agent 上，再发布新版本。读者是想教会 Agent 做某类事的开发者。手册怎样被选择、冻结和放进提示词，谁能装、风险等级怎样定，见 [xllm：cmd_skills](../../doc/zh_CN/xllm-cmd-skills.md)。

## 开始之前

先确定两件事。

第一，写哪一种。skill 有三种：work skill 放在 `cmd_skills/<name>/`，写一类事用哪些命令、步骤、检查方法和坑，会话带上它时正文整篇进入提示词；plan skill 放在 `plan_skills/<name>/`，写一类目标怎样拆分、排序、验收，不写命令；goal skill 放在 `goal_skills/<name>/`，是 Goal（Agent 的长期目标）自己保留的方法。大多数情况写的是 work skill。

work skill 还要决定给哪种会话用：为完成具体工作而创建的工作会话（`scope: work`，缺省），还是和用户对话的 UI 会话（`scope: ui`）。UI 手册会进入每一次对话，应当写得很短。

第二，命令从哪里来。skill 只能是文本，不能带命令、二进制或安装脚本。手册用到的命令要么是每个执行环境都有的标准命令，要么来自扩展工具包（`ext_tools` 类型的 PIKG，由 Zone 管理员在 Desktop 的“设置 › 扩展工具”或用 `buckyos ext-tools` 启用；自己做一个用 `buckyos pikg init --kind ext-tools` 开始），要么由主人自己装在节点上。手册只在 front matter 里写命令的名字。要随手册交付新命令，就做一个扩展工具包和一个 skill 包，各发各的。

工具：本文的命令都用 `buckyos` 命令行。装了 BuckyOS 的机器上是 `/opt/buckyos/bin/buckyos`，在装了 websdk（npm 包 `buckyos`）的项目里也可以用 `npx buckyos`。打包和检查是离线的；安装需要一个运行中的 Zone 和 Agent。环境准备见 [搭建开发环境](dev-environment.md)。

## 第一步：建目录

下面做一个检查音视频文件的 work skill，包名 `media-check`，手册名 `media_check`：

```text
media-check/
└── skills/
    └── cmd_skills/
        └── media_check/
            ├── SKILL.md
            └── references/
                └── no-duration.md
```

`skills/` 是包的内容，规则是：

- 每个 skill 是 `<种类目录>/<name>/SKILL.md`，可以再带 `references/` 下的文件。一个包可以有多个 skill，也可以混合三种。
- skill 目录里除了 `SKILL.md` 和 `references/` 不能有别的文件，否则整个包被拒绝；直接放在 `cmd_skills/` 下的单个 `.md` 不是 skill，同样被拒绝。`skills/` 根下的其他文件（比如一个 `README.md`）不报错，检查结果把它列在 `ignored_files` 里，安装时也不会落到 Agent 上。
- 所有文件必须是 UTF-8 文本。出现 `tools/` 目录或非文本文件，整个包会被拒绝。
- `<name>` 只能由字母、数字和 `_`、`-`、`.` 组成，不能以 `.` 开头，最长 200 个字符。建议只用小写字母、数字、`_` 和 `-`。

## 第二步：写 SKILL.md

### front matter

`SKILL.md` 以两行 `---` 包住的 front matter 开头：

```markdown
---
name: media_check
description: Check a delivered audio or video file with ffprobe — duration, codecs, resolution. Use it when a work must confirm that a media file it produced or received meets a stated length or format.
requires: a runtime with ffprobe (an extension package or the owner's own install)
commands: ffprobe
scope: work
---
```

front matter 不是完整的 YAML。解析器逐行读 `key: value`，值两端的引号会去掉；每个字段写一行，列表用逗号分隔，不要写多行值或 `- item` 形式的列表。

| 字段 | 取值 | 检查 | 说明 |
| --- | --- | --- | --- |
| `name` | 手册名 | 写了就必须和目录名相同，否则拒绝 | 可省略 |
| `description` | 一两句话 | 缺少时警告 `no_description` | 写清做什么、什么时候用。Agent 选手册时只看得到这一行 |
| `requires` | 自由文本 | 不检查 | 给人看的前提，显示在手册列表里 |
| `commands` | 命令名，逗号分隔 | 只有 work skill 能写，plan、goal 写了就拒绝 | 只列标准命令以外的命令 |
| `scope` | `work`、`ui`、`ui, work` | 其他值拒绝；只有 work skill 能写 | 缺省 `work` |
| `platforms` | `linux`、`macos`、`windows` 的组合 | 其他值拒绝 | 缺省不限。不鼓励只能在某些系统上用的手册，确实如此时才写。声明了的，会话所在执行环境的系统不在其中就拿不到这篇手册，点名给这样的执行环境的工作会被拒绝 |

plan 和 goal skill 不能写 `commands` 和 `scope`，通常只写 `name`、`description`、`requires`。早期手册里的 `baseline` 行不用再写：读到就忽略，检查也不看它。

`commands` 不需要列 shell 自带的工具和 BuckyOS 的标准命令（`agent-session`、`buckyos`、`aicc-tool`、媒体生成命令等，完整清单是 `src/frame/lib_opendan/src/baseline.rs` 的 `STANDARD_TOOLS`）。写不写 `commands` 不影响能否安装，也不影响 Agent 能否用这篇手册；它只用来显示：Skills 页、`skill status` 和安装计划列出每个命令来自哪个扩展工具包、Zone 里装没装这个包。系统不在用手册之前检查命令，命令在不在，运行时才知道；扩展工具包的在线项（例如 `ext-core` 的浏览器）在第一次用到时下载，见 [xllm：Agent Runtime](../../doc/zh_CN/xllm-agent-runtime.md)。

### 正文

正文是模型要读的内容。下面几条决定了它好不好用：

- 把要运行的命令放在 `bash` 或 `sh` 代码块里。检查工具从这些代码块里找出手册实际用到的命令，和 `commands` 比对；别的语言的代码块请标明语言。
- 写出怎样算做成。比如“Success: 每一项要求都由这段输出里读到的值满足，并报告读到的值”。模型最常缺的就是验收标准。
- 写坑，不写常识。模型已经会用 shell，手册的价值在于这个场景下特有的选项、顺序和陷阱。
- 不抄会过期的接口说明，写明去看 `--help`、`buckyos command describe` 或源码。
- 控制长度。work skill 的正文会整篇放进会话的提示词；UI 手册建议不超过 16 KiB，plan 手册不超过 3 KiB，超过会得到警告。长表格、少见的流程、完整示例放进 `references/`，正文里写明什么时候读、读哪个路径，路径写成安装后的位置，例如 `$OPENDAN_AGENT_ROOT/cmd_skills/media_check/references/no-duration.md`。
- plan skill 写“怎么拆、按什么顺序、怎么验收”，写“这一步需要一篇做 X 的手册”，不写具体命令，也不写 `create-worksession`、`--cmd-skill` 这类点名手册的写法。
- 不要复制密钥、令牌和个人数据。

下面这些写法不是错误，但安装时会作为风险提示给主人看，没有必要就不要写：让 Agent 下载脚本直接执行（`curl … | sh`），用包管理器装软件（`apt-get`、`pip install`、`brew install` 等），要 root（`sudo`），写出名字像密钥的全大写变量（含 `TOKEN`、`SECRET`、`PASSWORD`、`API_KEY` 等）。

`media_check` 的正文：

````markdown
# media_check

Read the facts of the file as JSON and check them against what the work asked for:

```bash
ffprobe -v error -show_format -show_streams -of json "<file>"
```

- Duration: `format.duration`, in seconds.
- Video size: `width` and `height` of the stream whose `codec_type` is `video`.

Success: every stated requirement is met by a value read from this output; report the values you read.

For containers that report no duration, read `$OPENDAN_AGENT_ROOT/cmd_skills/media_check/references/no-duration.md`.
````

Jarvis 模板自带的手册（仓库 `src/apps/jarvis_agent/agent/cmd_skills/` 等目录）是现成的参照。其中 `skill_authoring` 是 Agent 自己写手册时遵循的格式说明，内容和本节一致。

## 第三步：生成包元数据

在项目目录里运行：

```bash
cd media-check
buckyos --non-interactive pikg init . --name media-check --owner did:bns:<你的名字> --kind agent-skills --source ./skills
```

`skills/` 已经存在，所以它只生成两个文件（源目录不存在时，它还会写一个骨架）。`dapp_meta/app.json` 是包的身份，下面是 `--owner did:bns:devtest` 的结果：

```json
{
  "schema_version": 1,
  "did": "did:bns:media-check.devtest",
  "name": "media-check",
  "version": "0.1.0",
  "owner": "did:bns:devtest",
  "author": "did:bns:devtest",
  "show_name": "media-check",
  "categories": ["agent_skills"],
  "permissions": [],
  "selector_type": "single",
  "service_config_tips": {}
}
```

`categories` 必须是 `["agent_skills"]`。包的 AppId 由 `did` 得出，这里是 `media-check.devtest.bns.did`，后面的版本规则都按 AppId 认。

`dapp_meta/pikg.json` 描述怎样打包：唯一的子包 `agent_skills`，内容取自 `../skills`，输出到 `../dapp_dist`，文件名 `media-check-0.1.0.pikg`。

## 第四步：本地检查

```bash
buckyos pikg doctor ./dapp_meta
```

在项目目录里运行。命令行默认只能读当前目录、命令里给出的路径和少数系统目录；在别处运行时，`pikg.json` 指向的 `../skills` 不在可读范围里，会报 `metadata_schema` 错误（“read access is outside system-default”，用 `npx buckyos` 时是 `developer-default`）。这时加全局选项 `--allow-read <项目目录>`，后面用到的其他文件（比如签名用的密钥）也一样。

输出是 JSON。看两处：`data.healthy`，以及 `data.checks` 里名为 `skill_lint` 的一项。`media-check` 通过时是这样（节选）：

```json
{
  "name": "skill_lint",
  "status": "ok",
  "digest": "sha256:…",
  "skills": [{ "kind": "work", "name": "media_check", "scope": "work", "size": 518, "commands": ["ffprobe"] }],
  "warnings": []
}
```

检查分两类。会导致装不上的是错误：`skill_lint` 的 `status` 为 `error`，`healthy` 为 `false`。包括布局不对、缺 `SKILL.md`、带了 `tools/`、有非 UTF-8 文件、固定词写错、`name` 和目录名不同、plan 或 goal skill 写了 `scope` 或 `commands`。例如带了 `tools/install.sh` 的包会得到：

```text
`tools/install.sh`: a skill is text only and brings no command or install script; publish the commands as an extension package and name them in the manual's `commands`
```

其余列在 `warnings` 里，每条有 `code`、`level`、`where`、`note`，不影响 `healthy`：

| `code` | 级别 | 含义 |
| --- | --- | --- |
| `no_description` | 中 | 没有 `description` |
| `undeclared_commands` | 低 | 代码块里用了 `commands` 没列的命令 |
| `unused_commands` | 低 | `commands` 列了、正文却没提到的命令 |
| `ui_manual_large` | 低 | UI 手册超过 16 KiB |
| `plan_manual_large` | 低 | plan 手册超过 3 KiB |
| `plan_depends_on_commands` | 中 | plan 手册里出现了命令或点名手册的写法 |
| `network_script` | 高 | `curl … \| sh` 一类 |
| `package_manager` | 中 | 用了包管理器 |
| `privilege` | 高 | 用了 `sudo` |
| `secrets` | 中 | 出现名字像密钥的变量 |
| `ui_scope` | 中 | `scope` 含 `ui` |

注意：即使检查出错误，`doctor` 本身也以 0 退出，脚本里要判断 `healthy`。下一步的 `build` 遇到错误会直接失败。

## 第五步：打包

```bash
buckyos pikg build ./dapp_meta
buckyos pikg pack ./dapp_dist
buckyos pikg info ./dapp_dist/media-check-0.1.0.pikg
```

`build` 把 `skills/` 打成 `dapp_dist/agent_skills.tar.gz`，并生成 `APPDOC.json`（包的元数据文档）、`PACKAGE_META.json` 和记录构建结果的 `.buckyos-pikg-dist.json`。它和 `pack` 都会重新跑一遍同样的检查，有错误就不产出，报 `SKILL_LINT_FAILED`（退出码 6），`details.errors` 列出每一项。

`pack` 生成 `dapp_dist/media-check-0.1.0.pikg`（这个例子约 3 KB），并当场验证。`info` 严格验证整个包后输出它的身份，这个例子的要点是：

| 字段 | 值 |
| --- | --- |
| `valid` | `true` |
| `app.app_type` | `agent_skills` |
| `app.app_id` | `media-check.devtest.bns.did` |
| `subpackages[0].pkg_id` | `all.agent_skills.media-check.devtest.bns.did#0.1.0` |
| `app_doc_form` | `unsigned`（还没签名） |
| `signature_validation` | `not-present` |
| `offline_content_validation` | `passed` |

仓库里的 `test/skills_pikg_sample/` 是一个带一篇 work skill 和一篇 plan skill 的完整样例，可以复制到别处照着跑一遍。

## 第六步：装到自己的 Agent

### 谁能装

| 来源 | 谁能装 |
| --- | --- |
| `.pikg` 包（文件或 URL） | Agent 的主人，且主人是 Zone 管理员。主人的读写 Agent 也可以替主人装，前提是包的风险等级不是“高” |
| 目录、草稿 | 只有 Agent 的主人 |

包的风险等级由签名和来源决定，规则见 [xllm：cmd_skills](../../doc/zh_CN/xllm-cmd-skills.md) 的“权限”一节。对开发者来说要记住两点：没签名的包从 URL 装，风险等级是高；Agent 装一个没签名的包也按高算，这时命令以 `PASSWORD_REQUIRED` 停下，并给出要主人执行的命令。只读 Agent 什么都不能装（`PERMISSION_DENIED`）。

### 用命令行装

以主人的身份运行（`buckyos auth whoami` 可以看当前身份；Agent 的 ID 可以用 `buckyos agent list` 查，是完整的 AgentId，如 `jarvis.test.buckyos.io`）：

```bash
# 开发时直接装目录，包名取目录名
buckyos skill install ./skills --agent <agent_id>

# 装打好的包
buckyos skill install ./dapp_dist/media-check-0.1.0.pikg --agent <agent_id>

# 包放在网上时，也可以给 URL
buckyos skill install https://example.com/media-check-0.1.0.pikg --agent <agent_id>
```

安装分两步。Agent 先生成安装计划，什么都不写：列出每篇手册、会取代谁、会移除什么、版本判断、每个命令来自哪个扩展工具包以及 Zone 里装没装这个包（终端里只列出没有已装的包提供的命令），还有风险提示（上一步表格里的内容风险，以及取代同名手册、目录安装没有包摘要等）。终端里会问 `[y/N]`；非交互运行时要加全局选项 `--yes`（如 `buckyos --yes skill install …`），否则以 `CONFIRMATION_REQUIRED` 退出，错误详情里带着计划。确认后 Agent 校验计划摘要并复制文件，不运行任何东西。

`.pikg` 最大 64 MiB。命令行先在本地检查它，经控制面板把它放进 Zone，再由 Agent 自己读出来、重新检查并判定风险等级。

计划不在任何执行环境上检查命令。没装的扩展工具包不会阻止安装，要用时由 Zone 管理员用 `buckyos ext-tools enable <包>` 启用。

开发时用目录反复试最方便：目录装的包以目录名为身份，没有版本规则，改了手册再装一次，就会更新它的手册，并移除目录里已经没有的。

### 用界面装

在 Desktop 的文件里打开 `.pikg`，系统安装对话框会让你选一个自己的 Agent，显示同样的计划，确认后安装，完成后可以直接打开这个 Agent 的 Skills 页。Skills 页也能查看、停用、删除手册，管理草稿和 UI 手册集。

### 装好以后

```bash
buckyos skill list --agent <agent_id>
buckyos skill status --agent <agent_id>
```

`list` 列出 Agent 的手册，装上的会标出来源、来自哪个包和版本；加 `--stats` 能看到每篇手册被会话用过几次，以及有多少工作会话一篇手册也没带。`status` 显示每篇 work skill 的 `scope`、是否停用、声明的平台，以及每个命令来自哪个扩展工具包、Zone 里装没装这个包。

装上的手册只对之后新建的工作会话生效，已有的工作会话继续用它创建时冻结的版本。work skill 由创建工作会话的一方按 `description` 挑选；你也可以在对话里直接请 Agent 用这篇手册去做某件事。`scope` 含 `ui` 的手册装上后不会自动进入对话，要由主人加入 UI 手册集：

```bash
buckyos skill ui-add media_check --agent <agent_id>
```

加入以后，新的对话立刻带上它；已有的对话在下一次历史压缩时，或闲置超过一小时再继续时带上它。`ui-list` 查看当前集合，`ui-remove` 移出，`ui-reset` 恢复成模板的设置。暂时不想让新会话带某篇手册，用 `disable <name>` 停用，`enable <name>` 恢复。

## 发布与更新

改了手册以后，提高 `dapp_meta/app.json` 里的 `version`，重新 `build`、`pack`，再装一次。Agent 按 AppId 认包：

- 更高的版本是升级，新版本里没有的手册会被移除；
- 内容完全相同的同一版本可以重装；
- 同一版本、内容不同，或版本更低，都会被拒绝。所以改了内容一定要改版本号。

手册名和别的来源（模板自带的、本地的、别的包的）重名时，安装默认拒绝；加 `--replace` 才取代。卸载整个包用 `buckyos skill uninstall <app_id> --agent <agent_id>`，被它取代的模板手册会恢复；删除单篇用 `remove <name>`。

分发给别人之前先签名：

```bash
buckyos pikg sign ./dapp_dist/media-check-0.1.0.pikg
```

它用当前身份的私钥签 AppDoc，写入 `APPDOC.jwt`（同时保留 `APPDOC.json`）。当前身份是 `--identity` 选的那个；没有选时用能找到的唯一身份。在 BuckyOS 节点上运行时，命令行默认就是本机的设备身份，所以在节点上签名要用 `--identity` 选你自己的身份，或者用下面的 `--key`。只存在 BuckyOS App 钱包里的私钥在这里签不了。

也可以用 `--key <Ed25519 私钥 PEM 文件> --did <DID>` 直接指定密钥，用 `--out` 写到另一个文件而不是覆盖原包。签名不改变 AppDoc 的对象 ID，只改变整包的摘要，结果里有新旧两个摘要。签过名的包，`info` 显示 `app_doc_form: both`、`signature_validation: verified` 和 `signature.signer_did`。`info` 只验证签名和包里的公钥对得上；签名人是谁、算不算可信，由安装的那个 Zone 判断。

在 Agent 里打包的手册，用 `buckyos pikg sign <pikg> --as-agent` 签名：由 Zone 用这个 Agent 自己的私钥签，私钥不离开 Zone。这样的包在本 Zone 里算自签，风险等级低，Agent 可以不经主人密码装给自己。

目前分发就是把 `.pikg` 文件交给对方，或者放在一个 HTTPS 地址上。`buckyos skill install` 不接受应用目录里的 DID 作为来源（报 `SKILL_SOURCE_UNSUPPORTED`），普通的 `buckyos app install` 也不装这种包（报 `SKILLS_NOT_AN_APP`）。

## 另一条路：让 Agent 起草

如果手上已经有一份别的格式的说明（比如其他 Agent 产品的 `SKILL.md`、一个工具的使用手册），可以交给 Agent 改写成草稿，由主人审过再装：

```bash
buckyos skill import ./notes.md --agent <agent_id> --name notes-to-slides
buckyos skill drafts --agent <agent_id>
buckyos skill draft-show notes-to-slides --agent <agent_id>
buckyos skill install --draft notes-to-slides --agent <agent_id>
```

`import` 也接受 URL 或标准输入（`-`），`--scope work|ui|plan` 说明想做成哪一种，`--runtime` 指定在哪个执行环境上核实文本里提到的命令。Agent 会开一个工作会话，把文本拆成合适的种类，按固定格式写好，核实用到的命令，并在 `draft.json` 里写一段给主人的风险说明。草稿放在 Agent 根目录的 `skills_drafts/<slug>/`，不装就不生效，不要了用 `draft-discard` 删除。在对话里请 Agent“把这段做成 skill”，效果相同。

## 对应实现

- `src/frame/lib_opendan/src/skills.rs`：包布局检查（`place`）、lint 规则、安装计划与风险提示、命令来自哪个扩展工具包（`command_sources`）、版本规则的应用、目录包的更新、安装与删除、草稿
- `src/frame/lib_opendan/src/protocol/behavior.rs`：front matter 的解析与固定词校验
- `src/frame/lib_opendan/src/ids.rs`：手册名的字符规则（`validate_session_id`）
- `src/frame/lib_opendan/src/baseline.rs`：标准命令清单 `STANDARD_TOOLS`
- `src/frame/opendan/src/skill_packages.rs`：从 Zone 读取 skill 包、安装权限
- `src/frame/opendan/src/service.rs`、`home.rs`：Agent 服务的 `skills.*` 接口与权限检查；`home.rs` 读 Zone 的扩展工具包，给安装计划和 `skills.status` 标出命令的来源
- `src/kernel/buckyos-api/src/pikg_trust.rs`：PIKG 的安全等级、风险等级与版本规则（`decide_version`）
- `src/kernel/buckyos-api/src/app_doc.rs`：`agent_skills` 包类型
- `src/frame/control_panel/src/agent_signing.rs`：`--as-agent` 签名
- `src/frame/desktop/src/sysdlg/app_installer/KindFlows.tsx`：系统安装对话框里 skill 包的流程
- `src/frame/opendan/web/src/pages/Skills.tsx`：Agent 的 Skills 页
- `src/apps/jarvis_agent/agent/cmd_skills/skill_authoring/`：Agent 写手册与草稿时遵循的格式说明
- `src/apps/jarvis_agent/agent/behaviors/skill_import.toml`：把文本改写成草稿的 Behavior
- `test/skills_pikg_sample/`：skill 包样例
- `buckyos-websdk` 仓库的 `cli/modules/skill.ts`：`buckyos skill` 命令
- `buckyos-websdk` 仓库的 `cli/modules/skill_lint.ts`：`pikg doctor`、`build`、`pack` 里的 skill 检查
- `buckyos-websdk` 仓库的 `cli/modules/pikg.ts`、`pikg_archive.ts`、`pikg_protocol.ts`：`buckyos pikg` 的 `init`、`doctor`、`build`、`pack`、`info`、`sign`
- `buckyos-websdk` 仓库的 `cli/runtime/host.ts`：命令行的读写路径范围（`--allow-read`）
- `buckyos-websdk` 仓库的 `cli/core/identity.ts`：没有选身份时用哪个身份

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [OpenDAN Agent 开发指南](../../design/sdk/OpenDAN_Agent_Dev_Guide.md)（§2.4 skills）
- [PIKG 包类型](../../design/pikg/types.md)
