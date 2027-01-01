# AIWS 命令体系简化：三级权限 设计修订与 TODO

2026-12-31 · 规则由 owner 定完。**六步都已实施并通过真机验收（2027-01-01）。第五步在单独的分支 `aiws-command-levels-nodes` 上，等前四步部署以后再合**，见[实施记录](#实施记录)。

**要解决的问题**　授权一个宏，现在要填仓库、账号、根目录、程序、参数类型、调用上限，还要单独“核对节点授权”。普通人看不懂，填了也挡不住什么：程序用机器账号运行，`gh` 能访问哪些仓库由 GitHub 决定。新控制台把整段 JSON 传给 `workspace.py`，参数校验也没有实际作用。

**改完以后**　用户只看两件事：这个工作区在第几级，申请了哪些命令。能做到哪一步由执行的 Agent 本身的权限决定。

## 1. 已经定下的规则

**核心：尊重 Agent 本身已有的权限控制。** 宏以 Agent 的身份运行。Agent 能做的，宏就能做；Agent 不能做的，宏也不能做。AIWS 不另造一套权限，也不重复检查参数、目录和账号。

| Agent 已有的控制 | 在宏里怎么生效 |
| --- | --- |
| 能访问哪些服务和数据 | 用 Agent 的会话调用，服务拒绝就原样返回 |
| 名下有哪些机器 | 只查 Agent 的 Runtime 目录，收回或停用立刻生效 |
| 只读还是读写 | 只读 Agent 在机器上不能启动程序，也不能写文件，由节点执行器拒绝 |
| 每台机器的账号、工作根目录和开放的操作 | 由节点执行器检查，管理员收窄后宏跟着收窄 |

AIWS 自己只管三件事：主人允许了哪些命令，谁能发布和运行，第 3 级是否处于开发者模式。

owner 2026-12-31 确定的规则：

1. 工作区按后端宏的用法分三级。
2. 在工作区里添加命令要简单，不限制参数。BuckyOS 命令和自定义命令都一样。
3. 权限只从 Agent 身份上限制，见上表。
4. 自定义命令要 BuckyOS 处于开发者模式才能用。关掉以后不再启动新的运行，正在跑的跑完，授权保留，重新打开就恢复。
5. 不考虑旧工作区。VibeCoding 没有发布过，旧模板、旧命令和升级脚本直接删。
6. `file.copy`（在两台机器之间复制文件）保留，它是 Agent Runtime 自带的能力，不是自定义命令。它算第 2 级，不需要开发者模式。
7. 一个工作区只选一个 Agent 执行后端宏。主人只有一个 Agent 时不用选。
8. 后端宏可以定时运行，第 3 级和 `file.copy` 也可以，由主人逐个宏打开。

| 安全等级 | 宏能碰到哪里 | 边界由谁守 | 用户要做什么 |
| --- | --- | --- | --- |
| 1　不用后端宏 | 打开页面的人的浏览器，用他自己的权限 | 工作区权限 | 不用做 |
| 2　后端宏 + BuckyOS 命令 | Zone 里的服务；用 `file.copy` 在 Agent 名下的机器之间复制文件 | 服务按 Agent 身份鉴权；复制只能读写 Agent 在那台机器上的工作根目录 | 看命令，点允许 |
| 3　后端宏 + 自定义命令 | Agent 名下机器上的程序 | 那台机器的账号，BuckyOS 管不到 | 先开开发者模式，再看命令，点允许 |

等级由服务端根据宏申请的命令算出来，模板不能自己声明。没有申请任何命令的后端宏算第 2 级。这个“安全等级”和 12-16 定的“模板分三层”（保存即模板、带控件、当作 App）是两回事。

## 2. 改完后的样子

### 添加命令：只有名称和命令行

| 名称 | 命令行 |
| --- | --- |
| `gh` | （留空，等于名称） |
| `workspace` | `aiws-workspace` |
| `codex` | `cmd /c codex` |

- BuckyOS 命令的名称带点，如 `bucket.ls`，由系统提供，不用添加。自定义命令的名称不能带点，所以两类不会混淆。
- 命令行按空格和引号拆开，后面接上宏给的参数，直接启动程序，不经过 Shell。需要 Shell 时，把 `sh -c` 或 `cmd /c` 写进命令行。
- 不再填设备、账号、UID、根目录、仓库、参数类型和调用上限。

### 宏怎么写

```js
aiws.declare({ inputs: { … }, commands: ['bucket.ls', 'file.copy', 'gh'] })

const list = await aiws.buckyos.command('bucket.ls', { target: 'obj://bucket/…/releases/' })

await aiws.buckyos.command('file.copy', {
  from: { runtime: build, path: 'out/app.zip' },
  to: { runtime: test, path: 'incoming/app.zip' },
})

const r = await aiws.exec('gh', ['issue', 'list', '-R', repo, '--json', 'number,title'], { runtime })
// r = { state, exit_code, stdout, stderr, … }，业务是否成功由宏判断
```

`exec` 的选项只有 `runtime`、`cwd`、`env`、`timeout_ms`，都可以省略。`cwd` 默认是 Agent 在那台机器上的工作根目录。

`file.copy` 只要写清从哪台机器的哪个文件，复制到哪台机器的哪个位置。相对路径从 Agent 的工作根目录算起，目标已有同名文件时覆盖。`sha256` 可以不填，填了就先核对源文件。不再绑定设备、根目录和大小上限。

### 授权界面

```
这个工作区需要：第 3 级 · 在你的机器上运行程序
  gh                            同步 Issue、同步 PR
  workspace （aiws-workspace）   准备开发环境、生成计划、执行任务
由 [Jarvis ▾] 执行，可以使用它名下的所有机器
需要开发者模式（未开启）  [去开启]                      [允许]
```

- 命令行和名称不同时要一起显示，避免名称和实际执行的内容不一致。
- 主人只有一个 Agent 时，名字后面没有下拉。以后换 Agent 也在这里，点“允许”后从下一次运行开始生效，不用重新发布宏。
- 选了只读 Agent，而宏需要启动程序或写文件时，直接提示“这个 Agent 是只读的，做不了这些操作”，不等到运行时才失败。
- 点“允许”就保存授权，并发布这些宏。发布后默认只有主人能运行，开放给成员仍用现在的运行权限。
- 以后只有等级升高、命令变多或命令行改变时才再问。只改宏代码时，主人点一次发布即可。
- 不是管理员的人看到“请管理员开启开发者模式”，没有“去开启”按钮。

### 运行时选机器

- 宏指定了 `runtime` 就用它。没指定时用 Agent 的默认机器。默认是 Agent 自己的容器时，只有一台机器就用那台，有多台才在运行窗口里问。
- 可选的机器由 AIWS 服务向执行的 Agent 询问，成员和主人看到的一样。
- 宏只有一处比 Agent 自己少：不能用 Agent 自己的容器。那里没有操作记录，断线后无法核实命令有没有执行；也没有工作根目录的限制，`file.copy` 会碰到 Agent 自己的状态和凭据。
- 能运行宏的成员可以选这个 Agent 名下的任意一台机器。想收窄范围，就换一个机器更少的 Agent。

### 定时运行

- 由主人逐个宏打开，不再区分读命令和写命令。声明了 `confirm: true` 的宏每次都要人确认，仍然不能定时。
- 打开时就填好参数、选好机器，到点不再问。
- 到点时开发者模式关着，第 3 级就跳过这一次并写明原因，不补跑。重新打开后，下一次照常。

## 3. 保留和删除

**保留**，这些不是参数限制，用户也不需要填：

- 只有主人能发布，成员只能运行已发布的版本。
- 一次调用只启动一次。断线后按原操作编号核实，不重跑。
- `file.copy` 的断点续传、摘要核对、进度显示和写完再改名。单个文件的上限从 256 MiB 改成 512 MiB，和 Agent 自己的 `copy` 一样。
- 运行记录显示完整命令、机器、退出码和输出，凭据脱敏。
- 系统内部的上限：每次运行最多 500 次调用，单条命令最长 1 小时。每路输出从 128 KiB 提到 1 MiB，因为 `gh` 返回的一页 Issue 可能超过 128 KiB。

**删除**

| 位置 | 内容 |
| --- | --- |
| WebSDK `cli/runtime/` | `aiws_job.ts`、`aiws_project.ts`、`aiws_sandbox.ts`、`aiws_device.ts`、`vibe.ts`，约 3,200 行，以及对应测试。`github.*` 13 条、`coding.*` 6 条随之消失 |
| WebSDK `aiws_external.ts` | `external.run` 的全部内容：程序名黑名单、参数模板、环境变量名检查。`file.copy` 只删设备绑定和大小上限，契约保留 |
| OpenDAN `macros.rs` | 另写的一份文件复制，改用 Agent 自己的 `copy`（`transfer.rs`） |
| 控制面 `aiws_node.rs` | `node.aiws_job_set` 和按工作区开通节点作业 |
| 节点执行器 | `aiws.rs`、`aiws_job` 操作、`~/.buckyos-aiws` 受管目录及其登记 |
| Desktop | `DeviceBinding.tsx`、`deviceDirectory.ts`、`commandGrants.ts` 的大部分、三步授权向导，以及相应文案的 9 种翻译 |
| VibeCoding 模板 | `legacy/`、`src/`、`upgrade.mjs`、`verify-upgrade.mjs`、`make.ts --direct` 和旧版测试 |
| 仓库根目录 | `.aiws/prepare`，只有 `coding.project` 和旧工具用它 |

工作区里还没提交的 `DeviceBinding.tsx` 提示改动（12-31，黄框改成说明缺什么）也一起删，不单独提交。

## 4. TODO

按顺序做。前四步互相依赖，要一起上线，WebSDK 先发版。第五步等它们部署后再做。

### 第一步　命令提供方（WebSDK）

- [x] `cli/core/aiws_policy.ts` 只留 `system.info`、`bucket.ls`、`task.get`、`file.copy`。契约只剩名称、说明和参数格式。去掉绑定，`bucket.ls` 的桶和 `task.get` 的任务编号改成普通参数。`file.copy` 的参数改成 `from`、`to` 和可选的 `sha256`。
- [x] 删除上表列出的作业文件和测试。
- [x] 验收：目录只返回 4 条。Agent 有权读的桶能列出，没有权限的桶原样返回服务的拒绝。

### 第二步　宏声明和 AIWS 服务

- [x] `core/src/commands.rs` 和 `aiws/aiws.js`：`commands` 改成名称列表，去掉 `resource`、`version`、`max_calls`。加 `aiws.exec`。参数类型 `resource` 换成 `runtime`，可以按系统筛选。
- [x] 工作区保存一张命令表：执行的 Agent（只有一个）、自定义命令的名称和命令行、主人已允许的命令。只有主人能改。模板带命令表，但不带 Agent 和允许状态。
- [x] 发布的版本不再固定 Agent。每次启动时从命令表读取，写进运行记录。换 Agent 时，正在跑的由原来的 Agent 跑完。
- [x] `server/src/wish/macros.rs`：发布、准备和启动时，核对宏申请的命令都已允许。计算等级，随 `macro.commands` 返回。
- [x] 第 3 级在准备、启动和定时触发时检查开发者模式，读不到配置按关闭处理。已经启动的运行不再检查。服务已有读取权限，不用加 RBAC 规则。
- [x] 定时：去掉“只有读命令能定时”和逐条命令的定时开关，能否定时只看 `confirm`。定时里选好的机器如果 Agent 已经不能用，跳过并提示重选。
- [x] 旧格式的授权和发布在打开工作区时清掉，不做迁移。
- [x] 验收：没开开发者模式时，第 1、2 级照常，第 3 级不能启动并说明原因。运行途中关闭，本次跑完，下一次被拒。重新打开后不用再授权。第 3 级的宏能定时，关着开发者模式到点时跳过并显示原因。换 Agent 后不重新发布，下一次运行用新 Agent。

### 第三步　Agent 派发（OpenDAN）

- [x] `lib_opendan/src/macros.rs`：删掉 `bound_device_config`、作业派发和绑定核对。机器只按 Agent 的 Runtime 目录查，是否可用和 Agent 会话用同一份检查（`usable_runtime`），用 Agent 自己的执行权限提交。节点对读写 Agent 默认已开放 `exec`，不需要新授权。不另写只读、目录或账号的判断。
- [x] `file.copy` 改用 Agent 自己的 `copy`（`transfer.rs`），源和目标都按 Agent 的 Runtime 目录查。它已有断点续传、两端摘要核对和写完再改名；续传后摘要对不上会从头复制一次，仍不一致就报错。要补三样：复制记录改放在宏的运行目录，把进度和停止接到运行记录，断线后自动重连。补完删掉 `macros.rs` 里的那份。
- [x] 加 `macro.runtimes`，返回可用机器的编号、名称、系统和是否默认。
- [x] Agent 的机器被收回、停用或权限被管理员收窄时，直接返回拒绝原因，不换机器。
- [x] 验收：Agent 在会话里能执行的命令，宏里也能执行，账号、工作目录和退出码一致。从 Agent 移除一台机器后，宏立刻不能再用它，`file.copy` 的源和目标也一样。换成只读 Agent 后，`bucket.ls` 照常，启动程序和写文件被节点拒绝，拒绝原因显示在运行记录里。

### 第四步　Desktop 和模板

- [x] 做第 2 节的授权界面，替换“系统命令与资源”和三步向导。另做命令表的增删改，只有两个字段。定时开关放在宏的运行设置里，每个宏一个。
- [x] 运行窗口按第 2 节的规则选机器。运行记录沿用现在的展示。
- [x] 控制台模板升到 0.3.0。同步 Issue 和 PR 改用 `gh`，保留增量读取和续读。`external.run` 改成 `workspace` 命令。删掉 Runtime 表和“资源别名”，任务记录机器编号。
- [x] `workspace.py` 装成 `PATH` 里的 `aiws-workspace`，配置放在固定位置。这样各台机器用同一个命令行，Windows、macOS 和 Linux 各给一条安装命令。
- [x] 清理旧模板，更新 `test_finish_agent_tools_copy.py`、`test/aiws_vibe_coding/` 和相关用例。
- [x] 验收：新用户从模板建工作区，到第一次“同步 Issue”成功，授权只有“开启开发者模式”和“允许”两步，授权过程不填任何字段。前提是仓库已加进仓库表，机器已分配给 Agent，`gh` 已登录。

### 第五步　清理节点和协议

- [x] **先兼容，再删除。** 节点设置和执行器配置遇到不认识的字段或操作名会整份解析失败。点过“开通节点作业”的节点，设置里有 `aiws_job` 和 `aiws_dirs`，直接删类型会让 Agent 失去这台机器。读取时先忽略这些内容，下次保存时去掉。
- [x] 新旧执行器互通：旧 Agent daemon 可能仍上报 `aiws_job` 能力，新版要能忽略。操作账本里已有的作业记录也要能读出。
- [x] 删除控制面、调度器、节点执行器和 `node_updater` 里的作业代码。
- [x] 不自动删除机器上的 `~/.buckyos-aiws` 和 `~/.buckyos-aiws-roots-v1`，里面可能有没推送的代码。在说明里写清可以手动删。
- [x] 验收：带旧设置的节点升级后，Agent 照常能用这台机器。旧 daemon 连新 Zone 能执行普通命令。

### 第六步　文档

- [x] 改写[宏 PRD](../design/workspace/aiws-macro-target-runtime-prd.md) 的“命令系统的职责”、R1、R3、R4、R6。R6 的参数限制和本设计冲突，以本设计为准。
- [x] 更新 `doc/zh_CN/aiworkspace.md`、三份 `sdk/zh_CN/app-aiws-*.md`、模板 README，以及 `aiworkspace_run`、`aiworkspace_template_dev`、`buckyos_admin` 三个技能。
- [x] [项目布局设计](../design/workspace/aiws-vibe-coding-project-layout.md)依赖 `coding.project`，标为不再采用。

### 真机验收

- [x] Windows 和 Linux 开发机各跑一遍：准备开发环境、生成计划、执行任务。记录运行编号、机器、账号和退出码。同步 Issue 在 Linux OOD 上跑。Windows 作为 OOD 没有测，测试环境里没有。
- [x] 用非主人的成员运行一次已开放的宏，确认能选机器、改不了命令。
- [x] 执行中断网再恢复，确认没有重复执行。
- [x] 关闭开发者模式，在 Windows 和 Linux 之间用 `file.copy` 各复制一个大文件。中途断网能续传，两端摘要一致，写到工作根目录以外被拒绝。
- [x] 把“同步 Issue”设成定时，无人操作时连续跑两次，确认增量读取正确。

### 实施记录

2026-12-31 到 2027-01-01 完成。测试 Zone 是 390（[环境说明](aiws-vibe-coding-test-env.md)），工作区和运行都还在，可以按编号查看。

**控制台用例**（`aiworkspace.console.spec.ts`）：Linux 一轮 10 项全过，Windows 一轮 7 项通过，3 项因为没有配置跳过（换系统、发布测试、整理主题，Linux 那轮已过）。下表的退出码都是 0。

| 操作 | Linux：控制台工作机，账号 `dev` | Windows：控制台 Windows，账号 `buckyos` |
| --- | --- | --- |
| 准备开发环境 | `run_34pt3gx3ogv6n5tmmx3rwkuyos` | `run_h4tyltqtvrggk4bfebs3j25kdb` |
| 生成计划 | `run_zm4xsunzzuvaj3so523aozy2nz` | `run_23adwomvbyeumpgoq4j5sd54pm` |
| 执行任务 | `run_3yt4yln7vknxh76xtd2rsinr4p` | `run_tq2vceifh7qur4kymql3anozzw` |
| 同步 Issue（在 ood1 上，账号 `dev`） | `run_fn4ala5ni2cmq632pfgnsptf5p` | `run_zwtw4ndua6s4vzhzp62d7elpuu` |

**其他验收：**

| 项目 | 结果 |
| --- | --- |
| 成员运行 | `bob` 运行已开放的宏，自己选了 Linux 和 Windows 两台机器，都成功（`run_mcnzcpcpj2e76gviniek6bzin3`、`run_mjj6gjb27eij36isoxldv5p5i3`）。改命令表、允许、发布、开放、定时都被拒绝，`alice` 也一样 |
| 执行中断网 | Windows 断 50 秒（`run_v36konsqbxtcrshrlxyqeytivk`），Linux 断 75 秒，程序在断网期间结束（`run_nwi3nkrdn4p5emuq4p4ajogyqi`）。恢复后都拿到退出码 7，机器上只有一次启动 |
| `file.copy` | 关着开发者模式，Linux 到 Windows 400 MiB（`run_w4p75fsr6bdymgkanrybi76o6e`），反方向 400 MiB（`run_sn52zgrsdyde4o2vchijjmxw66`），中途断网 90 秒续传（`run_3j5rbeoeqhrflgl7jexnv2v4gi`），两端摘要都一致。写到工作根目录以外被拒绝 |
| 定时 | 每 5 分钟一次，无人操作连续两次。第一次只读到新开的 Issue（`run_uoeotdgpcarijzgkllnpqjreft`），第二次从上次的位置续读，只更新了改过标题并关闭的那条（`run_d3xjdqg4ikssey6trd3p4hk3xo`） |
| 开发者模式 | 运行途中关闭，本次跑完，新的被拒并说明原因。到点时关着，跳过并写明原因，重新打开后从下一个时点继续，不补跑。授权一直保留 |
| 收回机器 | 立刻不能再用，`file.copy` 的两端也一样 |
| 只读 Agent | `bucket.ls` 照常，启动程序和写文件被节点拒绝，原因写在运行记录里。换回原来的 Agent 后没有重新发布，下一次运行就由它执行 |
| 桶权限 | `bob` 的 Agent 读自己的桶成功，读 `alice` 的桶返回 `permission_denied`。管理员的 Agent 能读所有用户的桶，这是桶服务原有的规则 |

**第五步**，在同一个测试 Zone 上部署后验证。升级前 ood1 的设置里有 8 条 `aiws_dirs` 和 8 份作业专用配置：

- 升级后设置没有被改动，Agent 照常用这台机器（`run_qluce7htvtf3va2sx6cd5hheqn`）。保存一次节点设置后，只少了这 16 项，其他都没变，磁盘上的 `~/.buckyos-aiws` 也还在。
- 2026-12-30 的 daemon 仍上报作业能力，照常能用（`run_j7qbto5fvjjmdvvuiljh27f4ka`）。12-27 的旧 daemon 能执行普通命令和复制文件。

**实施中发现并修好的：**

- 复制大文件会占满机器上 2 GiB 的传输额度，七天内不能再读写文件。现在写完就释放。
- 只读 Agent 在真实 Zone 里一条宏都跑不了。
- 机器显示成内部编号。现在显示主人起的名字。
- daemon 是 2026-12-29 以前的构建（包括 ver0）时，启动程序要等 30 秒才报 `operation not found`。现在立刻提示更新 daemon。

**没有验证的：** Windows 作为 OOD；Agent 会话和宏逐条对照同一个命令（两边用同一份可用性检查和提交代码，真机上只核对了宏的账号、目录和退出码）。

**范围外的问题：** 删除一个 Agent 时，它主人的所有外部机器会断开约 30 秒再自动重连。control-panel 计算授权时读到已删除的 Agent 就整体失败。原有代码，没有改。

## 5. 已知风险

- **允许第 3 级，等于把这些机器的账号交给这个工作区的宏。** 授权界面要直说。想限制就给 Agent 配一个权限小的账号，或少分配机器。
- **`file.copy` 能覆盖工作根目录里的文件。** 如果那里放着会被别的程序执行的脚本，第 2 级的宏就能间接改变它。根目录设成整个用户目录时影响最大，建议给 Agent 单独设一个目录。
- **外部内容会进入开发工具的提示词。** Issue 正文可能诱导 Codex 或 Claude 执行别的操作。现在就有这个风险，参数限制也挡不住。定时运行时没有人看着，这个风险更大，建议只给同步这类宏打开定时。
- **开发者模式是整个 Zone 共用的。** 一个人开启后，Zone 里其他用户的工作区也能使用第 3 级，但仍要各自点允许。
- **Windows 的两个限制。** 命令行总长约 32,000 个字符，过长的提示词要写进文件再传路径。`.cmd` 程序不能直接启动，命令行要写成 `cmd /c …`。
- **程序不一定找得到。** 节点服务的 `PATH` 可能和用户登录后的不同。找不到时显示机器名和查找的程序名，请用户把命令行改成完整路径。
