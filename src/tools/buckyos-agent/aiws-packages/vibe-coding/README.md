# vibe coding工作台

AIWS 预装包 `vibe-coding.buckyos.bns.did`，模板 ID 为 `vibe-coding`。从「新建工作区 → 开发」创建独立工作区，使用方法见[官方说明](../../../../../doc/zh_CN/aiworkspace.md#vibe-coding工作台)。初始内容是带“样例”标记的示例行，不会执行，清除后填自己的仓库。

## 从哪里改

| 文件 | 用途 |
| --- | --- |
| `src/schema.mjs`、`src/samples.mjs`、`src/seed.mjs` | 表、字段和选项，样例行，画布与种子数据 |
| `src/blocks.mjs`、`src/edges.mjs`、`src/app.mjs` | 画布块、连线、HTML 控件及按钮到宏的绑定 |
| `src/actions.mjs` | 设备目标、固定命令模板、文件和参数类型 |
| `src/macros.mjs`、`src/macros/*.js` | 每个宏的声明和正文，`lib.js` 是共用函数 |
| `src/workflow.mjs`、`src/need.mjs` | 需求、计划、验证和交付的共用规则，界面与宏都用 |
| `src/ui/` | 五种页面：主画布、意图、需求、Review、发布与设置 |

| 宏 | 目标设备 | 作用 |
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

`github` 绑到有 `gh` 登录的 OOD。只有它能访问 GitHub，代码以 bundle 在设备之间传递，开发机、验证机和工作区都拿不到令牌。`github` 从不检出或执行候选代码。

开发机要先让执行器的沙箱可用，宏只用受限模式，不会放开权限：

- Windows 上的 Codex 没有配置沙箱时会降成只读，结果是“等待指令”。用管理员终端执行一次 `codex sandbox setup --elevated`。
- Ubuntu 24.04 默认禁止 Codex 自带的 `bwrap` 建用户命名空间，要给它加一份放行 `userns` 的 AppArmor 配置。

仓库自己提供这些脚本：

- `.aiws/verify.sh`：单仓检查，开发和联合验证都会跑。
- `.aiws/integration.sh`（可选）：联合检查。本次参与的仓库按工作区里的仓库名并排放，例如 `../sdk`。
- 候选构建的产物里放 `VERSION`、`SHA256SUMS` 和 `release-test.sh`，后者依次以 `depends`、`install`、`upgrade`、`regress` 调用。`depends` 检查测试机上有没有产物需要的服务和命令，不满足就阻断，后面不再执行。

验证机可在工作目录放 `hooks/claim.sh`、`hooks/release.sh` 占用和归还环境。样例仓库、测试环境和真机验收见 [test/aiws_vibe_coding](../../../../../test/aiws_vibe_coding/README.md)。

## 再生和测试

从 BuckyOS 仓库的 `src/` 开始。需要 Deno 2、Node、pnpm、git、Python 3、Desktop 的开发依赖和 Playwright Chromium。`macros_test.ts` 用真实 git 仓库和 `gh`、执行器的替身跑每个宏，不访问网络。再生模板还需要 `cargo build -p aiworkspace -p nfs_server` 的调试产物。可通过 `AIWS_BIN` 和 `NFS_BIN` 指定现有二进制的绝对路径。

```sh
P=tools/buckyos-agent/aiws-packages/vibe-coding
deno test -A "$P/macros_test.ts"
deno run -A "$P/make.ts"
uv run python -m unittest discover -s tools/tests -p 'test_finish_agent_tools_copy.py'
```

`make.ts` 复用 Desktop 独立测试服务，临时启动本机 AIWS 和 NFS。它在隔离工作区构建定义、提交示例内容，再导出 `controls/`、`templates/` 和 `aiws-manifest.json`。清单发生变化时自动递增 `app.json` 的补丁版本。将源码、版本、清单与导出文件一起提交。正常产品构建直接打包已导出的内容。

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

检查浏览器用例确实执行并通过。缺少 `AIWS_E2E_PIKG` 或指定其他包时，专用用例会跳过。
