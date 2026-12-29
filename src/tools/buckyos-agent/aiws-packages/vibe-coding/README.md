# vibe coding工作台

AIWS 预装包 `vibe-coding.buckyos.bns.did`，模板 ID 为 `vibe-coding`。从「新建工作区 → 开发」创建独立工作区，使用方法见[官方说明](../../../../../doc/zh_CN/aiworkspace.md#vibe-coding工作台)。主画布首次打开时显示初始化向导。可以填写主仓库，也可以先手动记录需求。两种方式都不会授权或运行宏。

## 从哪里改

| 文件 | 用途 |
| --- | --- |
| `src/schema.mjs`、`src/seed.mjs` | 表、字段和选项，画布、默认策略和提示词 |
| `src/blocks.mjs`、`src/edges.mjs`、`src/app.mjs` | 画布块、连线、HTML 控件及按钮到宏的绑定 |
| `src/actions.mjs` | 每个宏声明的 WebSDK 命令 ID、版本、资源和调用次数上限 |
| `src/macros.mjs`、`src/macros/*.js` | 每个宏的声明和正文，`lib.js` 是共用函数 |
| `src/workflow.mjs`、`src/need.mjs` | 需求、计划、验证和交付的共用规则，界面与宏都用 |
| `src/ui/` | 初始化向导、主画布、意图、需求、Review、发布与设置 |

| 宏 | 逻辑资源 | 作用 |
| --- | --- | --- |
| `gh-status`、`sync`、`scan-pr` | `github` | 只读检查、收录 Issue、扫描 PR |
| `draft`、`plan`、`develop` | `dev`，`develop` 另用 `github` | 整理意图、更新需求、拆分计划。执行器只读 |
| `start` | `github` | 核对仓库和基线，批准计划，不建远程分支 |
| `step` | `github`、`dev` | 开发一条 TODO，提交以 bundle 交给 OOD |
| `verify` | `github`、`dv` | 合到目标分支最新位置后联合验证 |
| `pr` | `github` | 推送分支，建主 Issue 和 PR，先查后建 |
| `audit`、`return` | `github`，`audit` 另用 `dev` | 审查 PR、发送审查意见 |
| `test` | `github`、`box` | 下载候选构建、核对散列和来源，在对应平台上跑发布测试 |
| `config`、`pack` | 不用设备 | 检查配置、生成交付清单 |

`github` 绑定到已登录 `gh` 的执行账号。只有该账号能访问 GitHub，代码以 bundle 在执行环境之间传递，开发作业、验证作业和工作区都拿不到令牌。`github` 从不检出或执行候选代码。

15 个宏使用 v4 声明。主人点「设置自动化」，选择需要的功能、执行 Agent 和设备。每个资源别名只填一次，仓库清单由控件预填，已有绑定沿用原范围。核对后点「授权并发布」，只发布所选的未发布宏，保留原有授权。配置检查、交付清单的命令清单为空，只需选 Agent。要调整范围、撤权或允许定时运行，打开「系统命令与资源」里的「逐条管理命令」。到「宏与授权」重新发布受影响的宏、设置运行成员和定时周期。模板不能选择设备路径、注入环境变量或指定运行脚本。

## 节点上的设备作业

本机 OOD 和其他 Zone 节点通过内置 Node Executor 执行作业，使用 `node_did`。独立 Agent daemon 使用 `executor_id`。两者都需要已安装的 BuckyOS Tool、可读写的执行 Agent 和管理员显式授予的作业权限。工作区授权不会更改设备策略。

1. 在“Agent 运行环境”中启用目标节点。用 `xagent runtime list --json` 核对所选 Agent 的运行环境 ID、连接器和配置 ID。节点通常使用 `host`，以实际登记值为准。原生 Agent 的本机别名仍通过节点执行器处理作业，不能绑定 `private`。
2. 节点管理员在 `nodes/<node>/settings` 的 `executor.profiles` 中给作业配置指定 Agent DID（`principals`）、非特权账号和专用 `workdir_roots`。Linux 的切换用户模式用 `run_as.uid` 和 `run_as.gid`。实际账号必须和绑定一致。显式配置与自动派生的配置同名时会覆盖它，建议为作业单设配置，保留原有 `host` 权限。
3. `ops` 包含 `open_stream`、`describe`、`query`、`cancel` 和 `aiws_job`。传送产物还需要源端的 `stat`、`read` 和接收端的 `mkdir`、`write`、`stat`、`rename`、`remove`。作业在首个工作目录的 `.buckyos-aiws/` 下运行。配置的 `env` 用 `AIWS_WORKSPACES` 和 `AIWS_REPOS` 指定工作区 ID 和 `owner/repo` 清单，均用逗号分隔。
4. `github` 使用 `AIWS_ISOLATED=0`。开发、验证和发布测试使用 `AIWS_ISOLATED=1`，绑定 `isolated=true`，只允许手动触发。管理员应先隔离作业，确保其无法读取 GitHub 或 BuckyOS 凭据、daemon 接入 URL 和个人文件。勾选确认和设置环境变量都不会创建沙箱。
5. 同一 OOD 同时承担这两类作业时，需要不同账号、工作目录和配置 ID。每个配置对应一个已登记的运行环境。在目标 Agent 的开发环境中，确认 `OPENDAN_AGENT_DID` 和 `OPENDAN_AGENT_ROOT` 指向该 Agent，按实际设置提供节点 DID、配置 ID 和绝对路径，再登记额外的运行环境。确认 `check` 结果包含 `aiws_job`，再回向导刷新。

```sh
xagent runtime register ood_dev --connector node_executor --node-did "$NODE_DID" --profile "$DEV_PROFILE" --root "$DEV_ROOT" --name "OOD · dev"
xagent runtime check ood_dev
```

只能按当前用户执行的机器无法在同一个宿主账号下隔离 GitHub 凭据，请使用另一受隔离的执行环境。

开发机要先配置执行器的沙箱。

- Windows 上的 Codex 没有配置沙箱时会降成只读，结果是“等待指令”。用管理员终端执行一次 `codex sandbox setup --elevated`。
- Ubuntu 24.04 默认禁止 Codex 自带的 `bwrap` 建用户命名空间，要给它加一份放行 `userns` 的 AppArmor 配置。

仓库提供以下测试。

- `.aiws/verify.sh`：单仓检查，开发和联合验证都会跑。
- `.aiws/integration.sh`（可选）：联合检查。本次参与的仓库按工作区里的仓库名并排放，例如 `../sdk`。
- 候选构建的产物里放 `VERSION`、`SHA256SUMS` 和 `release-test.sh`，校验清单需涵盖除清单自身外的每个文件，且每个文件都要有与候选提交一致的 GitHub 构建证明。测试脚本依次以 `depends`、`install`、`upgrade`、`regress` 调用。`depends` 检查测试机上有没有产物需要的服务和命令，不满足就阻断，后面不再执行。

验证机可在 `.buckyos-aiws/` 下放 `hooks/claim.sh`、`hooks/release.sh` 占用和归还环境。样例仓库、测试环境和真机验收见 [test/aiws_vibe_coding](../../../../../test/aiws_vibe_coding/README.md)。

## 升级已有的工作区

新模板不会改动已有画布或记录。0.1.17 工作区可在库中更新工作台控件，已有样例需由本人在「工作区配置」核对后点「清除样例」。以下脚本用于 0.1.16 的宏迁移。

完成 BuckyOS 升级并在主人的工作区库中安装本目录 `app.json` 对应版本后，在可信开发机上进入此源码目录。通过环境变量 `AIWS_TOKEN` 提供工作区主人的短期会话，只向自己的 HTTPS Zone 发起请求。先预览并核对目标、控件和宏清单，再传回该次预览的摘要。

```sh
node upgrade.mjs --zone https://your.zone --workspace ws_example
node upgrade.mjs --zone https://your.zone --workspace ws_example --apply "$DIGEST"
unset AIWS_TOKEN
```

脚本使用现有的对象导入和文档提交接口，一次替换未改动的 0.1.16 宏，再用 `ext.upgrade` 更新控件。保留原始业务表、个人设置和历史记录。宏源码或关键属性有改动时会在 `skipped` 列出，请手工核对后迁移。缺少预期对象或控件版本不匹配时停止。宏和控件是两个提交，中途停止可以重新预览后继续。旧的默认设备、账号和署名列不再决定执行权限。

升级后没有自动授权或发布。在「系统命令与资源」里确认权限、设备、仓库和限额，再发布各宏，需要时重新启用只读采集计划。旧的联合验证和验收记录仅供追溯，请重新验证后再交付。

## 再生和测试

从 BuckyOS 仓库的 `src/` 开始。需要 Deno 2、Node、pnpm、git、Python 3、Desktop 的开发依赖和 Playwright Chromium。`macros_test.ts` 用真实 git 仓库和 `gh`、执行器的替身跑每个宏，不访问网络。本地用例直接调用相邻仓库的 `buckyos-websdk/cli/runtime/aiws_job.ts`，其他布局可设置 `AIWS_JOB_FILE`。再生模板还需要 `cargo build -p aiworkspace -p nfs_server` 的调试产物。可通过 `AIWS_BIN` 和 `NFS_BIN` 指定现有二进制的绝对路径。

```sh
P=tools/buckyos-agent/aiws-packages/vibe-coding
deno test -A "$P/macros_test.ts"
deno run -A "$P/make.ts"
uv run python -m unittest discover -s tools/tests -p 'test_finish_agent_tools_copy.py'
```

`make.ts` 复用 Desktop 独立测试服务，临时启动本机 AIWS 和 NFS。它在隔离工作区构建定义、写入默认配置并保留空需求文档目录，再导出 `controls/`、`templates/` 和 `aiws-manifest.json`。清单发生变化时自动递增 `app.json` 的补丁版本。将源码、版本、清单与导出文件一起提交。正常产品构建直接打包已导出的内容。

## 独立验证预装路径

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
AIWS_E2E_TAG=vibe-coding pnpm exec playwright test -c playwright.aiworkspace.config.ts vibe-coding.spec.ts
```

确保 AIWS 的运行时已安装包含命令目录的新版 WebSDK。浏览器用例在本机用临时 Agent 走真实的宏领取、步骤记账和设备作业，GitHub 和编码工具使用替身。检查浏览器用例确实执行并通过。缺少 `AIWS_E2E_PIKG` 或指定其他包时，专用用例会跳过。
