# xllm：cmd_skills

Agent 能执行命令，但不天然知道某类事该用哪条命令、带什么参数、怎样确认做成了。BuckyOS 用 skill（手册）补上这一块：一篇纯文本手册，写给模型读。本文讲手册的机制：skill 是什么，三种 skill 各给谁用，会话怎样发现、选择、冻结和装配手册，手册与命令的分工，以及手册从哪里来、谁能装、Agent 自己能改什么。读者是想弄清手册怎样到达模型的贡献者和开发者。要动手写一篇手册、检查、打包并安装，见 [Skills](../../sdk/zh_CN/app-skills.md)。

## skill 是纯文本

一个 skill 是一个目录：`SKILL.md` 加可选的 `references/`。`SKILL.md` 开头是一段 front matter（元数据），后面是正文；`references/` 放正文按需读取的长材料。目录里只能有这两样，每个文件都必须是 UTF-8 文本。

skill 不带命令，也不带安装脚本。包里出现 `tools/` 目录或非文本文件会被拒绝，提示改做扩展工具包。这样分有三个原因：

- 安装手册只是检查和复制文件，什么都不运行。文字的风险比代码低，主人审一篇手册也比审一个程序容易。
- 命令在节点上运行，有自己的安装路径和风险等级（见下文“手册与命令的分工”）。把命令混进手册，等于让一段文字绕开这套检查。
- 同一个命令（比如 `ffmpeg`）可以被多篇手册、多个 Agent 共用，由系统统一安装一次，不必每篇手册各带一份。

本文标题里的 `cmd_skills` 是 Agent 根目录里存放命令手册的目录名，这类手册也叫 cmd skill。Agent 根目录的整体结构见 [xllm：Agent Runtime](xllm-agent-runtime.md)。

## 三种 skill

| 种类 | 目录 | 给谁用 | 怎样到达模型 |
| --- | --- | --- | --- |
| work（cmd skill） | `cmd_skills/<name>/` | 工作会话、UI 会话 | 会话创建时冻结，正文整篇放进系统提示词的 `## Commands` 一节 |
| plan | `plan_skills/<name>/` | 规划会话 | 不注入；会话按需读文件 |
| goal | `goal_skills/<name>/` | Goal 会话 | 不注入；Goal 的输入列出它用到的手册的路径，按需读 |

work skill 讲“这类事用哪些命令、怎么检查”。它的 `scope` 决定给哪种会话：`work`（缺省）给为完成具体工作而创建的工作会话；`ui` 给和用户对话的 UI 会话；`ui, work` 两种都可以。UI 手册会进入每一次对话的提示词，所以应当短。

plan skill 讲一类目标怎样拆分、排序和验收，不写具体命令，也不点名手册。规划会话把目标拆成若干 Todo（待办，每个 Todo 由一个工作会话完成），它读 plan skill 来决定怎么拆。Jarvis 模板的规划 Behavior（`plan_simple`）先用 `agent-session skill list --kind plan` 看有哪些，最多读两篇合适的。

goal skill 写给 Goal（长期目标，由检查脚本和定期唤醒持续推进）。Goal 的定义里列出它用到的手册，每次唤醒的输入在 `<current_skills>` 里给出名字和路径，Goal 会话需要时用 `cat` 读。内置的自我改进 Goal 的三项职责就各是一篇 goal skill（`self_improve_memory`、`self_improve_manuals`、`self_improve_tools`）。

只有 work skill 会被冻结进提示词。plan 和 goal skill 是“需要时去读”的方法说明，所以它们不能声明 `scope` 和 `commands`。

Jarvis 模板自带的手册可以作为参照：`cmd_skills/` 里有 `ui_core`、`browser`、`aigc_image`、`share`、`skill_authoring` 等；`plan_skills/` 里有 `plan_research`、`plan_software_change`、`plan_content_production`；`goal_skills/` 里有 `goal_delivery`、`goal_upkeep` 和上面的自我改进职责。

## front matter 在机制里的作用

`SKILL.md` 开头的 front matter 是给系统看的，正文是给模型看的。各字段在下面几个环节起作用（写法和检查规则见 [Skills](../../sdk/zh_CN/app-skills.md) 的“写 SKILL.md”一节）：

| 字段 | 起作用的环节 |
| --- | --- |
| `description` | 发现索引：选手册的一方只看得到这一行 |
| `requires` | 发现索引：原样显示的前提，给人和模型看 |
| `scope` | 选择与冻结：work skill 给工作会话、UI 会话还是两者 |
| `baseline`、`platforms` | 冻结：执行环境不满足的手册不注入 |
| `commands` | 状态与冻结：报告某个执行环境缺哪些命令、哪个扩展工具包能补上 |

## 发现索引

模型不会读遍所有手册，它看的是由 front matter 生成的索引。会话里运行 `agent-session skill list`，每篇手册一行，例如：

```text
media_check  [work] Check a delivered audio or video file with ffprobe. … — needs: extended environment — requires: a runtime with ffprobe — references: cmd_skills/media_check/references/ (1) — from media-check 0.1.0 — 518 bytes
```

一行里依次是名字、种类（`[work]`、`[ui]`、`[ui,work]`、`[plan]`、`[goal]`）、`description`，然后按需出现：需要的基线和平台、`requires`、`references/` 里的文件数、来自哪个包和版本、字节数；plan 和 goal skill 还给出读取路径，被主人停用的标 `OFF`。

常用的筛选是 `--kind work|plan|goal` 和 `--scope ui|work`。缺省不列停用的手册，`--all` 连同它们一起列。`--stats` 附上每篇手册被会话冻结的次数和最近一次时间。

`agent-session skill status [--runtime <id>]` 从另一个角度看：在某个执行环境上，每篇 work skill 是 `ready`，还是缺了哪些命令（并给出能补上它们的扩展工具包），还是根本不满足基线或平台。

因为选择只凭索引，`description` 是手册最重要的一行。写清“做什么”和“什么时候用”，选择的一方才能选对。

## 选择：会话带哪些手册

不同的会话由不同的一方决定带哪些手册。

```mermaid
flowchart LR
  creator["创建者点名<br/>--cmd-skill / todo add --skill"] --> work["工作会话"]
  parent["父工作会话的手册<br/>（未点名时继承）"] --> work
  uiset["UI 手册集<br/>模板 default_cmd_skills 或主人设置"] --> ui["UI 会话"]
  named["点名给规划会话的手册"] --> cand["skill_candidates<br/>（只作建议）"]
  cand --> plan["规划会话"] -->|todo add --skill| work
```

工作会话：创建者点名。`agent-session create-worksession` 用 `--cmd-skill <name>`（可重复），Todo 用 `todo add --skill <name>`。一个会话最多 8 篇（`MAX_CMD_SKILLS`）。点名的必须是存在、未停用、`scope` 含 `work` 的 work skill；点了 plan 或 goal skill 会被拒绝，并提示它们是按需读的。没有点名时，由工作会话派生的工作会话继承父会话冻结的手册；UI 会话和 Goal 的手册不会被继承。

点名的规则写在模板里，Jarvis 的是 `behaviors/skill_select_rule.inc`：按 `description` 选；每篇都会整篇进入提示词，所以只给用得上的，没有合适的就不给；手册是捷径，不是必须遵守的规定；手册的基线和平台要和工作所在的执行环境相符。

规划会话：只当候选。Jarvis 的 `plan_simple` 在 Behavior 的能力里声明 `cmd_skills = "candidates"`，点名给它的手册不会冻结，而是在第一条输入的 `<skill_candidates>` 里列成 `- name: description`。规划会话给每个 Todo 用 `--skill` 另行点名；没有 `--skill` 的 Todo 一篇手册也拿不到。

UI 会话：UI 手册集。新对话带的手册来自模板 `agent.toml` 里这一类会话的 `default_cmd_skills`：Jarvis 的私聊（`[session.ui]`）和群聊（`[session.group]`）都是 `["ui_core"]`。主人可以用 Agent 的 Skills 页或 `buckyos skill ui-add|ui-remove|ui-reset` 改它，改过的集合记在 `.meta/skills_state.json` 里，对私聊和群聊都取代模板的设置。集合里只能放未停用、`scope` 含 `ui` 的 work skill，最多 8 篇。

## 冻结

会话创建时，它的身份文字、入口 Behavior 以及 Behavior 通过 `meta.next` 能到达的所有 Behavior 一起冻结进会话配置，手册也在这时冻结。逐篇处理的规则是：

- 不存在的手册：创建失败，这是创建者的错误。
- 被主人停用的：不带，也不提示。
- 规划会话（候选模式）：只记名字和 `description`，作为候选。
- UI 会话里 `scope` 只有 `work` 的：不带。
- 执行环境不满足 `baseline` 或 `platforms` 的：不注入，记进“不可用”清单，附上原因。如果是创建者明确点名的，创建直接失败，提示换执行环境或换手册。
- 执行环境的检查确认缺少 `commands` 里某些命令的：照样冻结，附一句缺命令的说明。没被检查过的命令不算缺。

冻结的是去掉 front matter 的正文。之后安装、修订、停用手册，工作会话和 Goal 会话一直用冻结时的版本，只有新建的会话才看到变化。UI 会话例外：Agent 的提示词或手册变了以后，UI 会话在历史下一次被压缩时，或者闲置超过一小时再继续时，按当前的 UI 手册集和手册正文重新冻结一次。这样做的原因是让提示词在一段连续的工作里保持稳定：模型行为可复现，稳定的前缀也能被模型服务缓存；而压缩或长时间闲置之后，前缀本来就要重建，正好换上新的手册。

工作会话创建后，宿主在 `.meta/skills_state.json` 的 `usage` 里给它带的每篇手册记一次（没带手册也记一次），这就是使用统计的来源。

## 装配进提示词

冻结的手册由会话的装配器放进系统提示词的 `## Commands` 一节，提示词的整体顺序见 [xllm：LLM Context](xllm-llm-context.md)。

- 工作会话的这一节先有一句说明：下面的手册是为这个会话选的捷径，合用就用，有更好的做法也可以。然后每篇手册一个 `### <name>` 小节。
- UI 会话只带一篇手册时，直接放正文，不加小节标题。
- 某篇手册附了缺命令的说明时，紧跟在它后面告诉模型：这些步骤在这里跑不了，主人可以启用提供这些命令的扩展工具包（`buckyos ext-tools list`）。
- 最后列出“不可用”清单：哪些手册因为执行环境不满足而没带，需要它们的工作应当交给满足条件的执行环境上的会话。

`references/` 不进提示词。正文里写明路径（如 `$OPENDAN_AGENT_ROOT/cmd_skills/<name>/references/…`），模型需要时自己读。长材料放在这里，提示词只带每次都要用的部分。

## 手册与命令的分工

手册只写命令的用法，命令本身有三个来源：

1. 标准层：BuckyOS 给每个执行环境提供的命令，如 `agent-session`、`buckyos`、`aicc-tool`，以及 `gen_image`、`speech_to_text` 这类媒体理解与生成命令。清单在 `src/frame/lib_opendan/src/baseline.rs` 的 `STANDARD_TOOLS`，在执行环境里可以用 `xagent runtime baseline` 查看。这些命令和常见的 shell 工具一样，手册不必声明。
2. 扩展工具包：`ffmpeg`、`pandoc`、`python`、`chromium` 这类工具，打成 `ext_tools` 类型的 PIKG（BuckyOS 的包格式），由系统安装到节点上，Zone 里所有 Agent 共用，用 `buckyos ext-tools` 管理。其中核心扩展工具包 `ext-core` 提供的一组（`baseline.rs` 的 `EXTENDED_TOOLS`）就是 `extended` 基线的内容。
3. 主人在自己的节点上用别的方式装好的命令。

front matter 的 `baseline` 和 `commands` 把两边连起来。`baseline: extended` 表示手册需要核心扩展工具包里的工具；在 aios 容器里运行的私有执行环境声明为 `extended`，接入的节点可能只有 `standard`。`commands` 列出标准层以外的命令，它不触发任何安装，只用来：在 `skill status` 和安装计划里报告哪些命令缺失、哪个扩展工具包能补上；冻结时给缺命令的手册加说明；检查时比对正文实际用到的命令。缺命令不阻止安装，也不阻止冻结。

执行环境、基线的细节见 [xllm：Agent Runtime](xllm-agent-runtime.md)。

## 来源与记录

每篇手册有一个来源，`buckyos skill list` 和 `agent-session skill list --json` 的输出里都有：

| 来源 | 含义 |
| --- | --- |
| `package` | 随 Agent 模板来：模板的 `agent` 子包或 `agent_skills` 子包，模板升级时同步 |
| `installed` | 用 skill 包（`app_type` 为 `agent_skills` 的 PIKG）或一个目录安装 |
| `imported` | 从草稿安装 |
| `local` | Agent 自己的：自我改进 Goal 新增的，或根目录里直接写下的 |

两份记录文件在 Agent 根目录的 `.meta/` 下：

- `.meta/skills.json`：每篇装上的手册来自哪个包、版本、AppId、包摘要、安全和风险等级、谁批准的（Agent 替主人安装时，另记是哪个 Agent）。
- `.meta/skills_state.json`：停用记录、使用统计、主人设置的 UI 手册集、审计记录、自我改进 Goal 各项职责的开关。

模板同步不会覆盖已安装的包所拥有的文件，所以装上的手册不会被模板升级冲掉。

## 安装

安装分两步：Agent 先生成安装计划，不写任何东西；确认后再带着计划的摘要（`plan_digest`）安装，计划和实际不一致就拒绝。计划列出每篇手册、它会取代谁、会移除什么、版本规则的判断、缺失的命令和能补上的扩展工具包，以及给主人看的风险提示：取代同名手册、`scope` 含 `ui`、让 Agent 下载脚本执行、用包管理器装软件、要 root、读密钥类的环境变量、从文本导入而没有签名等。安装本身只是检查和复制文件，不运行任何东西。

包以 AppId 为身份：更高的版本是升级，同一版本内容不同或版本更低都拒绝；和别的来源同名的手册默认拒绝，显式要求才取代，卸载时被取代的模板手册恢复。具体的命令和规则见 [Skills](../../sdk/zh_CN/app-skills.md) 的“发布与更新”。

## 权限

装手册改变的是 Agent 以后怎么做事，所以安装、删除、停用和 UI 手册集都由主人掌握，Agent 只在下面的条件内替主人操作。

- 装 skill 包：调用者必须是 Zone 管理员，并且是这个 Agent 的主人。主人的读写 Agent 也可以替主人装（装给自己或主人的另一个 Agent），条件是包的风险等级不是“高”。删除同理：Agent 只能删除来自 skill 包、且记录的风险等级不是“高”的手册。只读 Agent 既不能装也不能删。
- 装目录、装草稿、停用和启用、改 UI 手册集、开关自我改进职责：只有主人。Agent 来做会被拒绝，并给出让主人执行的命令或页面。

skill 包的风险等级由签名决定。手册属于“Agent 文本”这一类内容：系统自带、可信发布者签名、本 Zone 用户或其 Agent 签名的包是低；没有签名、由联系人或不认识的人签名的是中；没有签名或签名人不认识、又是从消息附件或链接（包括用 URL 安装）来的，升为高。Agent 来装没有签名或签名人不认识的包时，不论声称的来源是什么，都按“从外面来”算，也就是高。所以 Agent 想装自己做的包，要先用 `buckyos pikg sign --as-agent` 签名，签名由 Zone 用这个 Agent 自己的私钥完成。

风险等级和上一节的风险提示是两回事：等级决定 Agent 能否不经主人密码安装；提示是对手册内容的提醒，主人确认安装时都会看到。

## Agent 自己改手册

Agent 能改的范围有限，凡是决定手册用在哪里、需要什么命令的部分，都留给主人。

修订：`agent-session skill revise <name> --file <新 SKILL.md> --reason <原因>`。只能改不来自包的手册（来源是 `local` 或 `imported`）；`scope`、`commands`、`baseline`、`platforms` 一变就拒绝，要改这些得写草稿。旧文本保存在手册目录的 `revisions/<毫秒时间戳>.md`，并写一条审计记录。

新增：`agent-session skill add <name> --file <SKILL.md> --reason <原因>`。只有自我改进 Goal 的会话和它派出的工作会话可以用，加的是来源为 `local` 的 work skill。它要通过和安装包相同的检查，必须有 `description` 和正文，`scope` 不能含 `ui`。

草稿：`skills_drafts/<slug>/`，布局和 skill 包一样，另有一个 `draft.json`，记录原文从哪里来、怎样拆分、在哪个执行环境上核实过哪些命令，以及给主人的一段风险说明。草稿有两个来源：主人交给 Agent 一段文本（`buckyos skill import` 或 Skills 页），Agent 用 `skill_import` Behavior 照 `skill_authoring` 手册把它改写成草稿；或者自我改进 Goal 写出需要主人决定的改动。草稿不会自动生效，要由主人查看后安装或丢弃，命令见 [Skills](../../sdk/zh_CN/app-skills.md)。

自我改进 Goal 是系统内置的 Goal，由模板开启（Jarvis 在 `agent.toml` 里写了 `[session.goal.self_improve] enabled = true`）。它有三项职责：`memory`（整理记忆）、`manuals`（让手册跟上实际工作）、`tools`（做 Agent 缺的工具），主人可以用 Skills 页或 `buckyos skill self-improve [duty] [on|off]` 逐项开关。`manuals` 职责对照带手册和不带手册的工作会话实际做得怎样（使用统计里记着没带任何手册的工作会话数），然后修订一篇 Agent 自己的手册、写一份草稿，或者给主人一条建议；什么都不改也是正常结果。

## 对应实现

- `src/frame/lib_opendan/src/skills.rs`：手册的列出、包检查（lint）、安装计划与风险提示、版本规则、修订、新增、UI 手册集、使用统计、草稿，以及 `.meta/skills.json`、`.meta/skills_state.json` 的读写
- `src/frame/lib_opendan/src/protocol/behavior.rs`：`SkillKind`、`SkillMeta`、front matter 的解析与校验（`split_front_matter`、`check_front_matter`、`skill_scope`、`skill_requirements`）、`MAX_CMD_SKILLS`、冻结结构 `FrozenPrompt`
- `src/frame/lib_opendan/src/state/behaviors.rs`：会话创建时的冻结（`freeze_config`）、UI 会话的重新冻结（`refrozen`）、点名检查（`check_named_skills`、`check_cmd_skill_names`）
- `src/frame/lib_opendan/src/runner/drive.rs`：UI 会话何时重新冻结（`refresh_frozen`）
- `src/frame/lib_opendan/src/api.rs`：创建会话时点名手册不可用即拒绝、工作会话继承手册、记录使用
- `src/frame/lib_opendan/src/runner/assembler.rs`：`## Commands` 一节（`commands_section`）和 `<skill_candidates>`
- `src/frame/lib_opendan/src/runner/goal.rs`：Goal 输入里的 `<current_skills>`
- `src/frame/lib_opendan/src/template.rs`：`default_cmd_skills` 与主人的 UI 手册集
- `src/frame/lib_opendan/src/xagent_cli.rs`：`agent-session skill list|status|revise|add`（索引行 `skill_line`），`create-worksession --cmd-skill`，`todo add --skill`
- `src/frame/lib_opendan/src/baseline.rs`：标准层命令清单 `STANDARD_TOOLS` 与 `extended` 基线的 `EXTENDED_TOOLS`
- `src/frame/lib_opendan/src/goal.rs`：判断会话是否属于自我改进 Goal
- `src/frame/opendan/src/skill_packages.rs`：从 Zone 读取 skill 包、风险等级、安装权限（`agent_may`）
- `src/frame/opendan/src/service.rs`：`skills.*` 接口的主人专属、只读 Agent 与管理员检查和分发
- `src/frame/opendan/src/home.rs`：`skills.*` 接口的处理，安装计划摘要的核对
- `src/frame/opendan/src/rootfs.rs`：模板 `agent_skills` 子包的同步，保留已安装包的文件
- `src/kernel/buckyos-api/src/pikg_trust.rs`：PIKG 安全等级与风险等级表、版本规则
- `src/kernel/buckyos-api/src/app_doc.rs`：`AppType::AgentSkills` 与 `agent_skills` 子包
- `src/apps/jarvis_agent/agent/agent.toml`：Jarvis 的 UI 手册集与自我改进 Goal 开关
- `src/apps/jarvis_agent/agent/behaviors/skill_select_rule.inc`、`plan_simple.toml`、`skill_import.toml`、`goal.toml`：选手册的规则、规划会话的候选模式、草稿生成、Goal 读手册的方式
- `src/apps/jarvis_agent/agent/cmd_skills/`、`plan_skills/`、`goal_skills/`：Jarvis 自带的手册；`cmd_skills/skill_authoring/` 是 Agent 写草稿时遵循的格式说明
- `src/frame/opendan/web/src/pages/Skills.tsx`：Agent 的 Skills 页
- `buckyos-websdk` 仓库的 `cli/modules/skill.ts`：`buckyos skill` 命令

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [OpenDAN Agent 开发指南](../../design/sdk/OpenDAN_Agent_Dev_Guide.md)（§2.4 skills）
- [PIKG 包类型](../../design/pikg/types.md)
