# 0.1.23 双仓项目测试入口

先按[测试环境说明](README.md)准备专用测试组织、两个测试仓、工作区和设备。沿用 `setup.mjs` 的 `workbench-app` 与 `workbench-sdk`，以及二者的 `API_VERSION`、单仓检查和联合验证。原仓库种子和旧版用例保持原样。下面的脚本只为这轮测试在应用仓新建版本入口分支。

## 本机复现

在 `buckyos/test/aiws_vibe_coding` 下执行。需要 Node 22 以上、Deno 2、Git、Python 3 和相邻仓库中的新版 WebSDK。也可把 `AIWS_JOB_FILE` 指向新版 `cli/runtime/aiws_job.ts`。使用非 root Linux 账号，确认主机允许创建用户、挂载、进程和网络命名空间，已安装 `unshare`、`mount`、`setpriv`、`chroot`。

```sh
deno test -A project_fixture_test.ts
```

测试创建临时的两个本地 Git 仓库，限制 Git 只能走本地文件协议，验证脚本预览、重复运行、入口授权和布局。接着在实际运行器上执行单仓修复、双仓联调、逐仓收回与联合验证。执行器和 GitHub 使用本地替身，结果只作开发回归。另可运行 `deno test -A prepare_test.ts` 检查 BuckyOS 三仓示例。

## 准备专用版本分支

沿用这轮验收的运行编号。配置文件中的 `github.repos.app.base` 保留原分支，通常为 `main`。SDK 基线由 `github.repos.sdk.base` 提供，示例为 `develop`。用配置指定的测试组织审查账号执行，先查看计划。

```sh
config=/secure/vibe/config.json
run=aiws-20261228-012abc
node project-fixture.mjs --config "$config" --run "$run"
```

确认组织、两个仓库和基线无误后，以下命令会向专用测试组织写入一个新分支。

```sh
node project-fixture.mjs --config "$config" --run "$run" --write
```

脚本读取应用仓的原基线，检查 SDK 目标分支，向应用仓的 `version/<运行编号>` 增加 `AGENTS.md`、可执行的 `.aiws/prepare` 和 `.aiws/project.json`。原应用分支和 SDK 保持原提交。相同运行编号再次执行会核对并复用已有入口，若入口内容不同则停止。记录输出中的分支与完整提交。需要新版入口时换运行编号。

## 从工作台确认和验证

1. 新建 0.1.23 工作台。应用仓短名填 `app`，勾选主 Issue，目标分支填上一步新建的 `version/<运行编号>`。先只录入应用仓，确认入口发现的 SDK 短名为 `sdk`，目标分支与配置相同。选产品主仓 `app`，版本 ID 使用本轮运行编号。主仓、开发和联合验证相关命令按已发布宏分别授权，开发与验证选 Linux。
2. 预览并核对 `.aiws/prepare` 所在提交。只授予应用仓时应显示缺少 SDK 权限。补齐授权、重新发布并确认后同步，版本目录应有同级的 `app/` 和 `sdk/`。保存版本目录、两仓提交和设备回执。整理意图、起草需求、拆分计划应共用此目录。
3. 按 [seed.mjs](seed.mjs) 的测试 Issue 准备需求。为单仓与联调场景分别创建任务，确认各仓角色和分支。任务英文名全工作区唯一，分支也使用不同名称。优先沿用已确认的分支，入口默认给出 `feature/<版本ID>/<任务英文名>`。
4. 执行、确认回传提交并运行联合验证。应用仓的 `.aiws/integration.sh` 会读取同级 `../sdk`，检查两个 `API_VERSION` 相等且导出结果正确。故障用例可以先只改一边的版本，预期联合验证报告接口不一致。

| 场景 | app | sdk | 启动目录 | 检查项 |
| --- | --- | --- | --- | --- |
| 应用单仓修复 | 修改 | 只读 | `app/` | 只改导出说明，接口版本相同，只有应用仓交回提交 |
| 系统与 SDK 联调 | 修改 | 修改 | 任务根 | 两仓同时把接口号加一，应用仓保留原首行并新增第二行接口号，联合验证通过 |
| SDK 独立修复 | 不参与 | 修改 | `sdk/` | 任务中只出现 SDK 工作树，运行 SDK 单仓检查 |

人工验收后检查主 Issue 和各有改动分支的 PR，保留运行、操作、提交、验证报告与链接，重复触发核对去重。原有 `run.mjs` 和历史 V 组仍按其原流程计分，不能代替这轮多仓真机验收。任务归档后通过工作台核实并回收工作树，测试版本分支不在旧版 `reclaim.mjs` 的 `<运行编号>/` 前缀内。保留分支供复查，确认后由测试组织维护者单独清理。
