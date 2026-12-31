# VibeCoding 控制台

AIWS 预装包 `vibe-coding.buckyos.bns.did`，模板 ID 为 `vibe-coding`。系统安装或更新后，每个用户的模板库里都有它，用「新建 → 开发 → VibeCoding 控制台」创建工作区。使用方法见[官方文档](../../../../../doc/zh_CN/aiworkspace.md#vibecoding-控制台)，画布、宏和设备工具的说明见 [`console/`](console/README.md)。

| 位置 | 内容 |
| --- | --- |
| `app.json`、`aiws-manifest.json`、`templates/` | 预装的模板快照，由 `make.ts --refresh` 生成，不手改 |
| `console/` | 控制台的源码：表、页面、前端宏、后台宏、设备工具和用例 |
| `legacy/` | 0.1.25 的快照，冻结。只供旧工作区的升级脚本和用例使用，不进安装包 |
| `src/`、`macros_test.ts`、`project_test.ts` | 0.1.x 工作台的源码和用例，用于生成 0.1.26 试用版 |
| `upgrade.mjs`、`verify-upgrade.mjs` | 0.1.x 旧工作区的升级和它的检查，遇到 0.2.0 及以后的包会拒绝 |

## 修改并重新生成

1. 改 `console/` 下的源码。
2. 提高 `console/app.json` 的 `version`。用户的模板库拒绝同一版本号下的不同内容。
3. 在 `src/` 目录生成并检查。需要 `cargo build -p aiworkspace -p nfs_server` 的产物，或用环境变量 `AIWS_BIN`、`NFS_BIN` 指定。

   ```sh
   P=tools/buckyos-agent/aiws-packages/vibe-coding
   deno run -A "$P/make.ts" --refresh
   deno test -A --no-config "$P/console/console_test.ts"
   uv run python -m unittest discover -s "$P/console/device" -p 'test_*.py'
   uv run python -m unittest discover -s tools/tests -p 'test_finish_agent_tools_copy.py'
   ```

`--refresh` 在临时目录里启动本机服务，按源码建一个工作区并导出，再整体替换这个目录下的快照。标准构建把它打成 `rootfs/libexec/buckyos-agent/aiws-packages/vibe-coding-<版本>.pikg`。用 `make.ts --console <新目录>` 可以只导出到别处。

已有工作区不随包更新。新版本只影响之后新建的工作区。

## 存量工作区

0.1.x 和 0.2.0 预览版建立的工作区保留原来的内容、授权、发布和运行记录，系统更新不改动它们，也不转换成新控制台。0.1.x 的表、宏和设备目录与新控制台不同，先在原工作区完成在途任务，再用新模板建工作区继续后面的工作。

需要升级旧工作区的后台宏时，按下文构建 0.1.26 并在原工作区升级。模板库里每个包只保留一个版本，低版本不能覆盖高版本，所以由主人这样做：

1. 在自己的模板库移除 `vibe-coding`，再安装 0.1.26 的 `.pikg`。这不影响已有工作区，也不影响其他用户。
2. 按下文预览、核对并应用升级。
3. 移除 0.1.26，再装回系统的 `libexec/buckyos-agent/aiws-packages/vibe-coding-<版本>.pikg`。不装回的话，要到下一个更高版本随系统更新时才会恢复。

### 0.1.26 试用版 · 直接运行项目工具

它是 0.1.25 工作区的升级目标，需按下文单独构建，由工作区主人确认授权和发布。旧版作业授权不包含 `exec`。遇到 `COMMAND_REBIND_REQUIRED` 时，先按原设备和操作号核对未完成步骤，保留原目录和本地改动。不要在原发布上把 `aiws_job` 换成 Shell 权限。

项目准备只需 `dev`。仓库和项目工具由设备管理员事先准备。工作台调用 `external.run@1`，一次传入一个 JSON 参数，得到原始退出码、标准输出和标准错误。宏只接受退出码为零、标准输出完整的 JSON 回执。Git 读取、工作树、隔离和验证由管理员选择的项目工具负责。通用命令路径不会拉取仓库、运行登录脚本或传送文件。

| 功能 | 独立授权 |
| --- | --- |
| 预览、同步、整理意图、更新需求、拆分和批准计划、开发、管理任务目录、联合验证 | `dev` 在本机使用管理员批准的 checkout。开发和验证都使用本地提交。运行一个普通测试脚本时可单独绑定它，无需安装项目工具 |
| 同步 Issue、扫描 PR、发送审查意见 | 只按需开放 `github` 对应的只读或写入命令。审查还用 `dev` 的 `review`，由开发机直接拉取指定 PR 并核对提交 |
| 交付 | 确认验收记录、目标分支和仓库状态后，`publish` 按已核准的本地提交执行 Git 推送，`github` 管理主 Issue，`proposal` 检查远端分支和提交再开 PR。分别明确授权 |
| 发布测试 | `github.candidate` 核验构建与签名，`file.copy@1` 的 `candidate` 资源显式复制一个文件。核对摘要和完成状态后，`box` 再读本地文件并核验摘要，然后测试。两个授权根下的相对路径均为 `.buckyos-aiws/artifacts/{sha256}`，目录由管理员准备，复制额度上限为 256 MiB |
| 检查配置、生成交付清单 | 只使用工作区数据 |

#### 配置开发机

参考工具位于相邻 WebSDK 的 `cli/runtime/vibe.ts`，也随新版本的 BuckyOS Tool 分发。可使用项目自己的工具，输入和回执格式见本目录的 `src/macros/tool.js`、`src/macros/project.js` 及参考工具的 `validateVibeInput`。自有工具按同样的权限和隔离条件部署。不要从待测分支安装执行程序或信任配置。

先准备独立的非特权执行账号、工作目录和工具链。核对账号看不到个人文件、BuckyOS 或 Agent 的密钥、签名凭据和其他任务的私有文件。把源码、配置和可执行文件放到任务不能修改的位置。多仓模式需要 Linux 用户、挂载、进程和网络命名空间，以及 `unshare`、`mount`、`setpriv`、`chroot`。禁止无法隔离时降级执行。配置中的 `isolated` 只记录设备准备情况。显式安排 Git 同步本地仓库，工具只从配置指定的本地分支读取版本，保留个人工作树的未提交改动。

例中项目工具在设备上读取 `/etc/vibe/ws_example.json`。这里的名称、账号、工作区 ID、运行环境 ID 和路径必须换成真实值。配置文件由设备管理员维护，每个工作区、每种用途单独配置，只列出批准的操作和仓库，仓库键使用小写。

```json
{
  "workspace_id": "ws_example",
  "runtime_id": "rt_dev",
  "name": "开发机",
  "account": "developer",
  "isolated": true,
  "actions": ["project.preview", "project.sync", "project.analyze", "project.plan", "project.develop", "project.inspect", "verify"],
  "repos": {
    "example/app": { "checkout": "/srv/src/app", "base": "main" },
    "example/sdk": { "checkout": "/srv/src/sdk", "base": "develop" }
  }
}
```

需要管理目录时另加 `project.handoff` 或 `project.reclaim`。未使用版本目录的旧任务按需允许 `analyze`、`prepare`、`worktree`、`develop`。审查用 `review`，推送、开 PR、测试分别由 `publish`、`proposal`、`box` 配置中的 `push`、`propose`、`test` 控制。不要给开发中运行的不可信代码提供写入凭据。参考工具在原设备的同一受管目录推送，需通过设备侧凭据管理器单独授权。如果要更换账号或设备，先显式交接并核对目标提交。

为 Agent 显式分配带 `exec`、`describe`、`query`、`cancel` 和 `open_stream` 的专用 profile。工作区主人在「系统命令与资源」为 `dev` 核对以下绑定，再确认并发布相应草稿。例中 `root` 必须与执行器公布的绝对根一致，`cwd` 是已存在的相对目录。Zone 节点用 `node_did` 代替 `executor_id`。程序、固定开关、角色和配置文件路径在绑定中固定，业务参数 `request` 是单独的 JSON 对象。宏不能设置程序或环境变量。

```json
{
  "runtime_id": "rt_dev",
  "executor_id": "exec-dev",
  "profile_id": "dev-project",
  "account": "developer",
  "uid": 2001,
  "os": "linux",
  "root": "/srv/dev",
  "cwd": ".buckyos-aiws",
  "program": "/opt/buckyos/libexec/buckyos-tool/runtime/deno",
  "argv": ["run", "--no-prompt", "--cached-only", "--no-config", "--no-lock", "--no-npm", "--no-remote", "--allow-read", "--allow-write", "--allow-env", "--allow-run", "--allow-sys", "/opt/buckyos/libexec/buckyos-tool/cli/runtime/vibe.ts", "dev", "/etc/vibe/ws_example.json", {"param": "request", "type": "json"}],
  "env": {},
  "timeout_ms": 3600000,
  "max_output_bytes": 131072
}
```

预览展示入口提交和说明。核对受信的 `.aiws/prepare` 后再批准布局，缺少依赖时请管理员核对设备清单。同步完成后，分析阶段复用只读基线，首次开发时按批准的清单建立任务分支和工作树。目录标识、任务锁、分支和版本记录保存在设备上。交接时先核对干净状态并冻结原目录，再单独转移数据。只有目标设备已具备对应提交，才能继续。归档前先核对所有本地提交已交付。回收任务工作树会保留本地开发分支和共享 Git 对象库。

#### 单独构建与升级

在 BuckyOS 仓库的 `src/` 下运行。需要可用的 AIWS、NFS 调试程序和本机回环端口。下例生成试用版 PIKG，保留导出目录供升级时核对宏和控件。构建和测试不会更新已安装的工作区。

```sh
P=tools/buckyos-agent/aiws-packages/vibe-coding
export STAGE="$(mktemp -d)"
deno run -A "$P/make.ts" --direct "$STAGE/vibe-coding"
python3 - <<'PY'
from pathlib import Path
from tools.finish_agent_tools_copy import _bundle, pack_aiws
import json, os, time

source = Path(os.environ["STAGE"]) / "vibe-coding"
app = json.loads((source / "app.json").read_text())
_, package = pack_aiws(app, _bundle(source), int(time.time()))
target = source.parent / ("vibe-coding-" + app["version"] + ".pikg")
target.write_bytes(package)
print(target)
PY
node "$P/verify-upgrade.mjs" /path/to/vibe-coding-0.1.25.pikg "$STAGE/vibe-coding-0.1.26.pikg" "$STAGE/vibe-coding"
```

升级时先安装匹配的工具包、桌面、Agent 和设备执行器，再将试用版装到主人的工作区库。通过环境变量 `AIWS_TOKEN` 提供工作区主人短期会话，在可信开发机上预览并确认变更。升级只更新未定制的草稿和控件，核对 `skipped`，处理旧版在途操作和任务后再授权与发布。

```sh
node "$P/upgrade.mjs" --direct "$STAGE/vibe-coding" --zone https://your.zone --workspace ws_example
node "$P/upgrade.mjs" --direct "$STAGE/vibe-coding" --zone https://your.zone --workspace ws_example --apply "$DIGEST"
unset AIWS_TOKEN
```

### 0.1.25 及更早版本

以下是当时预装包的配置和升级说明，供核对历史发布和设备目录。新版宿主会停止需要隐式导入文件的旧步骤。若需要这些功能，按上文升级并重新授权。

| 宏 | 逻辑资源 | 作用 |
| --- | --- | --- |
| `gh-status`、`sync`、`scan-pr` | `github` | 只读检查、收录 Issue、扫描 PR |
| `project` | `github`、`dev` | 预览主仓说明和项目布局，按入口提交同步版本 |
| `lifecycle` | `github`、`dev` | 检查任务目录，核实交接，归档回收 |
| `draft`、`plan`、`develop` | `dev`，`develop` 另用 `github` | 整理意图、更新需求、拆分计划。执行器只读 |
| `start` | `github`、`dev` | 核对仓库和基线，批准计划，不建远程分支 |
| `step` | `github`、`dev` | 开发一条 TODO，提交以 bundle 交给 OOD |
| `verify` | `github`、`dv` | 合到目标分支最新位置后联合验证 |
| `pr` | `github` | 推送分支，建主 Issue 和 PR，先查后建 |
| `audit`、`return` | `github`，`audit` 另用 `dev` | 审查 PR、发送审查意见 |
| `test` | `github`、`box` | 下载候选构建、核对散列和来源，在对应平台上跑发布测试 |
| `config`、`pack` | 不用设备 | 检查配置、生成交付清单 |

`github` 绑定到已登录 `gh` 的执行身份。代码以 bundle 在执行环境之间传递，`github` 作业不检出或执行候选代码。开发作业可以使用同一个身份。此时仓库代码也可能访问本机文件和凭据，请只运行可信代码。

17 个宏使用 v4 声明。主人点「设置自动化」，选择需要的功能、执行 Agent 和设备。每个资源别名只填一次，仓库清单由控件预填，已有绑定沿用原范围。核对后点「授权并发布」，只发布所选的未发布宏，保留原有授权。配置检查、交付清单的命令清单为空，只需选 Agent。要调整范围、撤权或允许定时运行，打开「系统命令与资源」里的「逐条管理命令」。到「宏与授权」重新发布受影响的宏、设置运行成员和定时周期。模板不能指定设备路径、注入环境变量或上传可执行脚本。

### 节点上的设备作业

本机 OOD 和其他 Zone 节点通过内置 Node Executor 执行作业，使用 `node_did`。独立 Agent daemon 使用 `executor_id`。两者都需要已安装的 BuckyOS Tool、可读写的执行 Agent 和管理员显式授予的作业权限。分配节点、开通节点作业、授权并发布工作区宏是三个独立的操作。

#### 在本机 OOD 上开通

1. 在“设置 → Agent 运行环境”中开放节点并分配给 Agent。若已显示“已启用”，直接回到工作台。使用 GitHub 作业时，请先确认节点上的 `gh` 已登录。
2. Zone 所有者在桌面中打开该工作区和“设置自动化”。如果使用工作区独立页面，请先通过授权提示中的链接在桌面中打开工作区。按需选择 GitHub、开发或验证功能，在“配置资源”中选择该 Agent 和 OOD。分别核对工作区、作业类型和仓库范围，再点“确认开通节点作业”。无需另建系统账号或登记运行环境。
3. 核对工作区命令和限额，点“授权并发布”。在“工作区配置”里运行“检查 OOD1 GitHub CLI”，确认登录身份和仓库可见性。开发、验证和发布测试只能手动触发。

向导通过控制面板的 `node.aiws_job_set` 开通或撤销单项权限。`aiws_setup` 和开通请求用 `kind` 区分 `github` 和 `coding`，`isolated` 记录节点声明的隔离状态。节点 DID、Agent DID、工作区 ID 和作业类型共同决定 `aiws-ws-…` 授权配置 ID。节点单独登记持久工作目录。换 Agent 时重新授权，原目录保持不变。原有 `host` 权限不变。

每项节点权限限定 1 至 50 个 `owner/repo`。同一节点、Agent 和工作区内的多个开发资源（如 `dev` 和 `dv`）共用开发权限。取消向导会保留已开通的节点权限。追加项目依赖时，在项目预览下点“核对设备与授权”。其他资源可从“逐条管理命令”调整。先确认增加节点权限，再更新工作区绑定并重新发布受影响的宏。收窄范围时可撤销节点作业权限后重新开通。仅想撤销一条宏命令时，在工作区使用“逐条管理命令”。

若没有开通选项，请确认控制面板运行在目标 OOD 上，所选 Agent 可读写且已启用节点，`executor.owner_agents` 允许执行命令（`exec`），并且没有同名的手工配置覆盖该 Agent 的默认配置。允许的目录必须覆盖节点给该工作区登记的持久根。

#### 节点如何选择执行身份

Desktop Lite 在 Windows 和 macOS 上使用当前桌面用户。Linux 节点使用 `executor.owner_agents.run_as` 指定的非特权身份，系统核对 UID 和主组 GID。未开放宿主执行的节点不会自动开放，也不会退回 root。

默认情况下，GitHub 和开发配置都使用 `AIWS_ISOLATED=0`。只有托管的开发配置额外设置 `AIWS_JOB_KIND=coding`，不能执行 GitHub 作业。两类作业使用不同的配置和工作目录，共用身份时没有系统级隔离。

需要隔离不可信代码时，可使用已隔离的设备。Linux 节点也支持管理员预先指定独立的开发身份。请先确保它无法读取 GitHub 或 BuckyOS 凭据、daemon 接入 URL 和个人文件。设置 `AIWS_ISOLATED=1` 只声明已完成隔离，不会创建沙箱。

在 `nodes/<node>/settings` 的 `executor.profiles["aiws-coding"]` 中加入下列示例配置。保留其他配置，将 UID、主组 GID、主目录和 Agent DID 换成本机真实值。UID 必须与 GitHub 账号不同，UID 和 GID 都不能为 0。

```json
{
  "run_as": { "uid": 2001, "gid": 2001 },
  "workdir_roots": ["/home/aiws-coding"],
  "principals": ["did:web:jarvis.example.com"],
  "env": { "AIWS_ISOLATED": "1" },
  "ops": ["open_stream"]
}
```

`aiws-coding` 只声明可选的隔离账号和目录，`ops` 必须只有 `open_stream`。配置存在时，向导遵循该配置的 Agent 清单和账号约束，校验失败不会自动改用共用身份。若 `owner_agents` 本身已隔离且标记为 `AIWS_ISOLATED=1`，向导只提供开发作业。账号选择规则见 `src/kernel/buckyos-api/src/node_executor.rs` 的 `aiws_node_account_and_roots`。

#### 管理员手动配置其他节点或自定义运行环境

对于远程节点、已有专用配置或不支持向导开通的节点，仍可按以下步骤登记。独立 Agent daemon 沿用签发设备时的账号、权限和配置，按 `executor_id` 选择。

1. 在“Agent 运行环境”中启用目标节点。用 `xagent runtime list --json` 核对所选 Agent 的运行环境 ID、连接器和配置 ID。节点通常使用 `host`，以实际登记值为准。原生 Agent 的本机别名仍通过节点执行器处理作业，不能绑定 `private`。
2. 节点管理员在 `nodes/<node>/settings` 的 `executor.profiles` 中给作业配置指定 Agent DID（`principals`）、非特权账号和专用 `workdir_roots`。Linux 的切换用户模式用 `run_as.uid` 和 `run_as.gid`。实际账号必须和绑定一致。显式配置与自动派生的配置同名时会覆盖它，建议为作业单设配置，保留原有 `host` 权限。
3. `ops` 包含 `open_stream`、`describe`、`query`、`cancel` 和 `aiws_job`。传送产物还需要源端的 `stat`、`read` 和接收端的 `mkdir`、`write`、`stat`、`rename`、`remove`。作业在首个工作目录的 `.buckyos-aiws/` 下运行。配置的 `env` 用 `AIWS_WORKSPACES` 和 `AIWS_REPOS` 指定工作区 ID 和 `owner/repo` 清单，均用逗号分隔。
4. `github` 使用 `AIWS_ISOLATED=0`。开发、验证和发布测试使用 `AIWS_ISOLATED=1`，绑定 `isolated=true`，只允许手动触发。管理员应先隔离作业，确保其无法读取 GitHub 或 BuckyOS 凭据、daemon 接入 URL 和个人文件。勾选确认和设置环境变量都不会创建沙箱。
5. 手动配置的两类作业需要不同账号、工作目录和配置 ID。自定义配置 ID 必须与登记的运行环境一致。在目标 Agent 的开发环境中，确认 `OPENDAN_AGENT_DID` 和 `OPENDAN_AGENT_ROOT` 指向该 Agent，按实际设置提供节点 DID、配置 ID 和绝对路径，再登记额外的运行环境。确认 `check` 结果包含 `aiws_job`，再回向导刷新。

```sh
xagent runtime register ood_dev --connector node_executor --node-did "$NODE_DID" --profile "$DEV_PROFILE" --root "$DEV_ROOT" --name "OOD · dev"
xagent runtime check ood_dev
```

在本机 OOD 上使用共用身份时，请直接使用向导生成的权限，手动配置不接受 `AIWS_JOB_KIND`。

#### 开发与验证环境

请在运行窗口核对执行器。设备按本次确认的选择启动 `codex` 或 `claude`。Linux 和 macOS 上通过向导开通的共用账号开发作业会在节点的 `PATH` 末尾追加执行账号的 `~/.local/bin`，仅用于启动这两个工具。执行器不加载交互式 Shell 的配置。隔离账号和手动配置的设备需要确保工具在作业的 `PATH` 中。

开发机要先配置执行器的沙箱。

- Windows 上的 Codex 没有配置沙箱时会降成只读，结果是“等待指令”。用管理员终端执行一次 `codex sandbox setup --elevated`。
- Ubuntu 24.04 默认禁止 Codex 自带的 `bwrap` 建用户命名空间，要给它加一份放行 `userns` 的 AppArmor 配置。

仓库提供以下测试。

- `.aiws/verify.sh`：单仓检查，开发和联合验证都会跑。
- `.aiws/integration.sh`（可选）：联合检查。本次参与的仓库按工作区里的仓库名并排放，例如 `../sdk`。
- 候选构建的产物里放 `VERSION`、`SHA256SUMS` 和 `release-test.sh`，校验清单需涵盖除清单自身外的每个文件，且每个文件都要有与候选提交一致的 GitHub 构建证明。测试脚本依次以 `depends`、`install`、`upgrade`、`regress` 调用。`depends` 检查测试机上有没有产物需要的服务和命令，不满足就阻断，后面不再执行。

验证机可在 `.buckyos-aiws/` 下放 `hooks/claim.sh`、`hooks/release.sh` 占用和归还环境。样例仓库、测试环境和真机验收见 [test/aiws_vibe_coding](../../../../../test/aiws_vibe_coding/README.md)。

### 同步 Issue

首次“同步 Issue”读取每个仓库未关闭的 Issue，后续读取更新，包括关闭和重开。跳过 PR 和含 `aiws:delivery` 的交付 Issue。每条正文最多保留 6,000 字符。手动和定时同步共用进度，按仓库 ID 和编号更新，保留人工补充和处理状态。

`github.issues@1` 每次取一页，按 UTF-8 回执大小分批。单轮最多调用 100 次，新增与更新合计达到 2,000 行或约 4 MiB 时暂停。当前批次的变更和续读位置同时写回。完成前保持同一个查询起点，完成后才推进“已同步到”。主画布提示“尚未读完”时点“继续同步”。若 GitHub 上的记录在翻页时变动，排序也可能变化。需要重新核对全部未关闭的 Issue 时，在“同步进度”清空该仓的“已同步到”和“续读位置”再同步，已有便签继续沿用。

### 产品主仓和版本目录

从 0.1.23 起，新工作区先点“工作区配置 → 项目与版本目录”。产品主仓使用该仓库的目标分支作为入口。主 Issue 可以放在另一仓。版本 ID 和任务英文名均用小写英文字母开头，只用小写字母、数字和中划线，最多 48 字符，避开末尾中划线和系统保留名。发布版本号、任务标题可另行修改。

1. 用 `github.bundle` 在 GitHub 设备读取入口分支并保留对应提交。开发设备读该提交的 `AGENTS.md` 和 `.aiws/prepare`，核验文件类型和可执行位。没有入口时走内置单仓流程。存在脚本时，主人先核对提交、说明和脚本，再信任这个提交并预览布局。禁止使用任务分支或 PR 中的脚本。
2. 查阅布局，核对 GitHub、开发和验证设备的仓库权限。缺少授权时点“核对设备与授权”，在 `github.bundle` 和 `coding.project` 下分别补齐仓库，按提示核对节点授权。点“保存授权并核对发布”，核对“准备项目版本”的两份仓库清单后点“发布”。回到项目页点“重新预览布局”，沿用已核准的主仓提交和设备。依赖无需再填回仓库表。点“同步当前版本”获取全部参与仓的提交包。开发设备先在临时目录检出并检查整组工作树，再切换 `versions/<版本 ID>/base/`。整理、写需求和拆计划只读使用最近同步成功的一组提交。
3. 批准时核对逐仓角色、分支和提交。若版本前进，重新分析或确认沿用原基线。运行时使用同一任务 ID 对应的 `versions/<版本 ID>/tasks/<英文名>/`。运行器先准备所有修改仓的分支，逐仓挂出工作树并核验后才启动执行器。中途失败请在原设备重试。收回部分提交后重试只补未收回的提交。联合验证合入有改动的分支并固定只读依赖。验收后为实际改动的分支开 PR。
4. 重新授权或重启后核对执行账号、持久根和工作区标记。开发设备在 `$HOME/.buckyos-aiws-storage` 登记存储身份，受管节点还登记根目录。遇到存储标记不符时先恢复原挂载。换机前处理未提交和被忽略的文件，收回提交。原设备核实并冻结目录后，在新设备授权并继续同一任务。原机离线时不能假定已交接。完成任务后先检查目录和占用，再确认归档并回收。逐仓注销工作树，共用的 Git 对象库保留。

项目模式使用非 root Linux 执行账号，需要 Git、支持用户、挂载、进程及网络命名空间的系统，以及 `unshare`、`mount`、`setpriv` 和 `chroot`。BuckyOS 示例入口使用 Python 3。写入边界无法落实时作业停止。GitHub 凭据只在 GitHub 端配置。共用宿主身份时仍需信任编码工具和测试代码。

### 编写准备入口

参考 [BuckyOS 入口](../../../../../.aiws/prepare) 和 [AGENTS.md](../../../../../AGENTS.md)。在产品主仓提交可执行文件 `.aiws/prepare`。无位置参数准备版本，传唯一英文名准备任务。入口在固定提交的只读主仓副本中启动，系统工具可用，网络关闭。不能自行拉取、推送或修改 Git 引用。

- 标准输入为一个 JSON 对象，包含 `phase`、`version`、`versionRoot`、`root`、`primary` 和 `repos`。任务另带 `task`、`worktree` 和冻结的 `description`。根据实际任务内容和批准范围计算布局。
- `phase=plan` 时向标准输出写一个 JSON 对象。下例是双仓任务。短名决定同级目录，`cwd` 只能为 `.` 或参与仓短名。版本计划不填开发分支。任务计划中每个 `write` 仓指定分支，`read` 仓只读检出批准的提交，`skip` 不建工作树。壳仓可省略自身。一个版本最多 40 个仓，一次批准最多 40 个开发分支。
- `phase=apply` 时运行器已经挂好工作树，脚本按本次输入的 `root` 检查文件和完成准备。只有任务的修改仓可写。退出码非零即中止。重试应能复用上次已完成的步骤。

```json
{"cwd":".","repos":[{"name":"app","repo":"example/app","base":"main","role":"write","branch":"feature/v1/export"},{"name":"sdk","repo":"example/sdk","base":"develop","role":"read"}]}
```

### 工作树脚本

未选择产品主仓的旧工作区保留 0.1.22 流程。拆分计划和执行 TODO 共用 `coding.worktree`。每次运行先用 `github.bundle` 取到工作区配置且已授权的各仓库提交包，最多 40 个仓库。开发设备在本工作区的 Git 缓存上创建工作树。规划时执行器从主仓库只读查看源码，开发时进入当前 TODO 的仓库和分支。其余仓库按短名并排检出目标分支的提交，供执行器参考。

「工作区配置 → 工作树脚本」留空时使用内置 `git worktree`。项目需要定制时，由开发设备的执行账号先审阅并安装[示例脚本](../../../../../test/aiws_vibe_coding/hooks/worktrees/buckyos.sh)。以下命令从 BuckyOS 仓库根目录执行，已有同名文件时请先核对内容。

```sh
hooks="$HOME/.buckyos-aiws/hooks/worktrees"
install -d -m 700 "$hooks"
test -e "$hooks/buckyos.sh" || install -m 700 test/aiws_vibe_coding/hooks/worktrees/buckyos.sh "$hooks/buckyos.sh"
```

在工作区填 `buckyos` 并保存。脚本与主目录下各级脚本目录必须由执行账号或 root 持有，不能是符号链接，也不能允许同组或其他用户写入。脚本在设备上以执行账号运行，需能找到 `sh` 和 `git`。只安装受信任的脚本。

- 脚本短名和任务英文名都以小写英文字母开头，只用小写字母、数字和中划线，最长 48 个字符，避开系统保留名和末尾的中划线。规划名默认由需求编号生成，如 `plan-req-1`。TODO 名在批准前可编辑，留空时按仓库短名和分支生成。
- 运行器在 `<开发作业根>/.buckyos-aiws/workspaces/<工作区 ID 的 SHA-256>/tasks` 下创建任务目录，首次准备时从这里调用 `sh "$HOME/.buckyos-aiws/hooks/worktrees/buckyos.sh" fix-wslc-timeout`。脚本只接收任务英文名这一个参数。
- 标准输入每行一个仓库，依次为仓库短名、裸仓库缓存绝对路径、目标提交 SHA、分支名，字段以制表符分隔。分支名为 `-` 时使用 detached HEAD。脚本读完清单，并在 `$PWD/$1/<仓库短名>` 创建对应的 Git 工作树。
- 运行器校验工作树、分支和提交。准备成功后复用目录，运行报告记录实际路径。准备失败可重试，脚本应保留已创建的工作树。任务用途、脚本、仓库或分支发生冲突时会停止。有未提交的改动时，在原设备继续同一条 TODO。

## 升级已有的工作区

从 0.1.24 升至 0.1.25，先更新 Desktop，再安装工作台包并执行下方升级预览。标准工作区只更新工作台控件和“准备项目版本”宏草稿，保留项目预览、已有任务、Issue 和续读位置。由主人核对后重新发布该宏。若运行时提示“授权已变更”，可从弹窗或“宏与授权”中对应的宏点“重新发布……”。改过共享仓库范围后，其他引用旧授权的宏也需逐一重新发布，并按需重新启用定时任务。

从 0.1.23 升级到 0.1.24，先更新 Zone、负责执行的 Agent 和 GitHub 设备使用的 BuckyOS Tool，确认 `github.issues@1` 允许 `offset`。在库里安装新版包后执行下方升级预览。标准工作区应只新增 `sync-data.resume`（续读位置）、更新 `macro-sync` 和工作台控件。已有 Issue、人工补充、处理状态和已准备的项目目录都会保留。升级后由主人核对 GitHub 授权并重新发布“同步 Issue”。旧版提示“这次没有读完，下次从断点继续。”的仓库会重新扫描未关闭的 Issue。无需新建工作区。

从 0.1.22 升级到 0.1.23 时，先更新桌面、节点执行器、BuckyOS Tool、Agent daemon 和 OpenDAN，确认命令目录支持 `coding.project`。主人在“逐条管理命令 → 核对节点授权”核对并登记旧根。下面的升级预览列出旧任务的仓库、原分支、提交、设备和 `tasks/<任务>/<仓库>`。核对后再应用，保留原授权，已有任务继续用原工作树、脚本和目标分支。脚本新增项目与任务字段、“准备项目版本”和“管理任务目录”宏并更新相关画布。重新核对命令限额与仓库范围，重新发布更新过的草稿。新任务在配置产品主仓并同步后启用版本目录。

升级到 0.1.22 前，先更新节点执行器、BuckyOS Tool 和负责运行宏的 OpenDAN，确认命令目录已有 `coding.worktree`。从 0.1.21 升级时，以下脚本新增两个可空字段 `policy-data.worktree_hook` 和 `plan-data.task_name`，更新工作台控件和「拆分开发计划」「批准开发计划」「执行下一项」三个宏草稿。检查 `github.bundle` 的调用额度（每仓一次，上限 40），按原有开发设备和仓库范围授权 `coding.worktree`（仅手动，每次运行一次），再重新发布这三个宏。

新模板不会改动已有画布或记录。从 0.1.19 或 0.1.20 升到 0.1.21，只需在库中更新「开发工作台」控件。主画布的「原始意图」和「候选需求」直接显示已有的 `inbox` 和 `candidates` 记录，无需重新同步、整理或授权。Issue 便签只读，候选便签可点开审阅。接受候选后，工作台用来源 ID 连到对应的需求文档。手写便签仍可在自由画布上移动和回复。

0.1.17 工作区可在库中更新工作台控件，已有样例需由本人在「工作区配置」核对后点「清除样例」。以下脚本也支持 0.1.16 的宏迁移。

完成 BuckyOS 升级，并在主人的模板库中安装目标版本（0.1.25 见 `legacy/`，0.1.26 用 `--direct`）后，在可信开发机上进入此源码目录。通过环境变量 `AIWS_TOKEN` 提供工作区主人的短期会话，只向自己的 HTTPS Zone 发起请求。先预览并核对目标、控件和宏清单，再传回该次预览的摘要。

```sh
node upgrade.mjs --zone https://your.zone --workspace ws_example
node upgrade.mjs --zone https://your.zone --workspace ws_example --apply "$DIGEST"
unset AIWS_TOKEN
```

脚本使用现有的对象导入和文档提交接口，一次提交缺少的字段和未定制的宏，再用 `ext.upgrade` 更新控件。保留原始业务记录、个人设置和历史记录。宏源码或关键属性有改动时会在 `skipped` 列出，请手工核对后迁移。缺少预期对象或控件版本不匹配时停止。宏和控件是两个提交，中途停止可以重新预览后继续。旧的默认设备、账号和署名列不再决定执行权限。

升级后没有自动授权或发布。在「系统命令与资源」里确认权限、设备、仓库和限额，再发布各宏，需要时重新启用只读采集计划。旧的联合验证和验收记录仅供追溯，请重新验证后再交付。

## 再生和测试

从 BuckyOS 仓库的 `src/` 开始。需要 Deno 2、Node、pnpm、git、Python 3、Desktop 的开发依赖和 Playwright Chromium。`macros_test.ts` 用真实 git 仓库和 `gh`、执行器的替身跑每个宏，不访问网络。本地用例直接调用相邻仓库的 `buckyos-websdk/cli/runtime/vibe.ts` 和 `aiws_job.ts`，其他布局可设置 `AIWS_JOB_FILE`。再生模板还需要 `cargo build -p aiworkspace -p nfs_server` 的调试产物。可通过 `AIWS_BIN` 和 `NFS_BIN` 指定现有二进制的绝对路径。

```sh
P=tools/buckyos-agent/aiws-packages/vibe-coding
deno test -A "$P/macros_test.ts" "$P/project_test.ts" ../test/aiws_vibe_coding/{prepare_test,project_fixture_test}.ts
uv run python -m unittest discover -s tools/tests -p 'test_finish_agent_tools_copy.py'
```

`make.ts` 复用 Desktop 独立测试服务，临时启动本机 AIWS 和 NFS。它在隔离工作区构建定义、写入默认配置并保留空需求文档目录，再导出 `controls/`、`templates/` 和 `aiws-manifest.json`。清单发生变化时，试用版在指定目录递增补丁版本。标准构建只打包控制台的快照。

打包后执行 `node "$P/verify-upgrade.mjs" /path/to/vibe-coding-0.1.24.pikg /path/to/vibe-coding-0.1.25.pikg`。也可用 0.1.22 或 0.1.23 作为源版本。脚本通过 Python 3 读取包版本，在临时 AIWS 和 NFS 服务中用旧模板创建工作区，检查预览、升级和重复执行。0.1.23 和 0.1.24 用例还会核对原有 47 条 Issue、人工补充、同步断点及缺少授权时的项目预览。

## 独立验证预装路径

安装、更新、存量工作区和恢复由 [`test/aiws_vibe_coding/preinstall.test.mjs`](../../../../../test/aiws_vibe_coding/preinstall.test.mjs) 在本机服务上检查，见[验收说明](../../../../../test/aiws_vibe_coding/README.md#系统预装和存量工作区)。下面的步骤用打好的包跑浏览器用例。

以下步骤也从 `src/` 开始。只向临时目录写入 PIKG。`pack_aiws_packages` 会用产物替换传入目录下的包源码，务必只传构建副本。

```sh
export AIWS_STAGE="$(mktemp -d)"
uv run python - <<'PY'
import os, shutil
from pathlib import Path
from tools.finish_agent_tools_copy import pack_aiws_packages

dest = Path(os.environ['AIWS_STAGE'])
pkg = Path('aiws-packages/vibe-coding')
shutil.copytree(Path('tools/buckyos-agent') / pkg, dest / pkg)
raise SystemExit(pack_aiws_packages(dest))
PY
export AIWS_E2E_PACKAGE_VERSION="$(node -p "require('./tools/buckyos-agent/aiws-packages/vibe-coding/app.json').version")"
export AIWS_E2E_PIKG="$AIWS_STAGE/aiws-packages/vibe-coding-$AIWS_E2E_PACKAGE_VERSION.pikg"
buckyos pikg info "$AIWS_E2E_PIKG"
cd frame/desktop
AIWS_E2E_TAG=vibe-console pnpm exec playwright test -c playwright.aiworkspace.config.ts vibe-console.spec.ts
```

确保 AIWS 的运行时已安装包含命令目录的新版 WebSDK。浏览器用例在本机用临时 Agent 走真实的宏领取、步骤记账和设备作业，GitHub 和编码工具使用替身。检查浏览器用例确实执行并通过。缺少 `AIWS_E2E_PIKG` 或指定其他包时，专用用例会跳过。
