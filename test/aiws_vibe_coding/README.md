# vibe coding 工作台真机验收

用真实的 Zone、设备、浏览器和专用 GitHub 组织，跑 [TODO](../../notepads/aiws-vibe-coding-todo.md) 里的 K01–K04 和 V01–V09。浏览器用例在 `src/frame/desktop/tests/dv/aiworkspace.devices.spec.ts` 和 `aiworkspace.vibe-coding.spec.ts`，这里是搭建、预检、执行和回收的脚本。

已经搭好的一套环境见 [测试环境](../../notepads/aiws-vibe-coding-test-env.md)。本文说明怎么另搭一套，以及怎么执行和回收。

所有脚本默认只读，加 `--write` 才写。只会写配置里列出的两个测试仓库，遇到 `buckyos`、`buckyos-enterprise`、`fogworks`、`xunleiopen` 直接拒绝。

## 要准备什么

| 项目 | 要求 |
| --- | --- |
| GitHub | 专用测试组织，两个公开仓库 `workbench-app`（开 Issues）和 `workbench-sdk`。一个在 OOD1 上用的账号，一个写测试数据和代表审查者的账号，都只授权这两个仓库 |
| Zone | 一台可还原的 Linux 虚拟机，装好新版 BuckyOS 与 WebSDK。OOD1 专用账号上有 `git` 和 `gh`，只授权 GitHub 命令 |
| 账号 | 工作区主人（Zone 管理员）、开发者、观察者 |
| 开发机 | Linux 加 Codex 两台（一台备用）、Windows 加 Codex 一台、macOS 加 Claude Code 一台，执行器已登录 |
| 验证机 | 一台干净的 Linux，有 `clean` 快照 |
| 本机 | Node 22 以上、`gh`、仓库里 `src/frame/desktop` 的依赖和 Playwright Chromium |

凭据只放在各自的机器上。GitHub 登录只在 OOD1 和本机，开发机和验证机不要登录 `gh`。

## 搭建

1. 在网页上建测试组织，GitHub 没有给个人账号建组织的接口。再建两个空的公开仓库。OOD1 用一个单独的 GitHub 账号，只邀请它为这两个仓库的协作者（写权限）。写测试数据可以用组织所有者的细粒度令牌，资源所有者选测试组织，只选这两个仓库，给 Contents、Issues、Pull requests、Actions 写权限。两边必须是不同账号，GitHub 不允许要求修改自己的 PR。
2. 在 OOD1 上以运行命令的账号（绑定中指定的专用系统账号）登录：`gh auth login --hostname github.com`。浏览器里要用这个单独的账号授权，用无痕窗口免得误用自己的账号。预检会核对：这个账号能写测试仓库以外的仓库，或与审查账号相同，都不能开跑。要演练故障时，把 `faults/gh` 和 `faults/fault` 装到 `/usr/local/bin`，它包在真正的 `gh` 外面，平时原样转交。
3. 复制 `config.example.json` 到仓库外，填 Zone、账号的密码文件、组织和归档目录。`reviewer_config_dir` 用 `GH_CONFIG_DIR=<目录> gh auth login` 单独登录，不使用你自己的 `gh`。
4. 创建两份专用工作区。把输出中的 `workspaces` 对象写回配置。下一轮换新工作区时需要重新登记授权。

   ```sh
   cd test/aiws_vibe_coding
   node workspace.mjs --config /secure/vibe/config.json --run aiws-20261227-0a1b2c --write
   ```

5. 先隔离开发和验证环境。每个设备都使用独立的非特权账号和专用工作目录。除 OOD1 外，均需在独立的隔离环境中运行 Agent daemon，保证作业看不到 GitHub、BuckyOS 或设备接入凭据。隔离标记仅用于确认这些前提已满足。Deno、Git、sh、对应的工具都必须在该账号的 PATH 上。登记前核对各角色的 `binding.account`、`profile_id`、`os` 和 `isolated`。

6. 按设备角色登记，每台设备执行一次，包括 OOD1。用生成的访问 URL 启动 Agent daemon 后删除 URL 文件。

   ```sh
   node enroll.mjs --config /secure/vibe/config.json linux 工作机 /home/dev/work /secure/vibe/linux.url --write
   ```

   将输出的 `exec-…` 写入 `devices.<角色>.runtime`。登记脚本为每个 profile 开通 `aiws_job` 和产物传输，将 `AIWS_REPOS`、`AIWS_WORKSPACES` 限定到这次验收的仓库和工作区。不要开通通用 `exec`。配置中的 `stop`、`start` 供 V04 和 V08 演练重启。`shell` 是测试管理员从本机进入授权工作目录的命令，只供预检和回收使用。
7. `node setup.mjs --config … --write` 把两个样例仓库的首个提交推上去，并各建一个同号 Issue。
8. 需要独占验证机时，按 [hooks](hooks/README.md) 放占用脚本。`dv_reset` 是回滚快照的命令，整轮开始和回收时执行。

各系统的注意点：

- Windows：设备上要有完整的 Git for Windows（宏通过 git 自带的 `sh` 跑检查脚本，MinGit 不够）。Codex 要先配置沙箱，否则它会忽略 `workspace-write`、按只读运行，一条命令也执行不了。用管理员终端执行 `codex sandbox setup --elevated --user <机器名>\<用户> --codex-home <用户目录>\.codex`。访问 URL 文件必须属于运行 daemon 的用户。
- macOS：daemon 要在有图形登录的会话里启动。由 `launchd` 启动时，系统的“本地网络”权限会挡住同网段的连接，要在“系统设置 → 隐私与安全性 → 本地网络”放行，或让 Zone 走路由可达的地址。
- Linux：Ubuntu 24.04 默认禁止普通程序建用户命名空间，Codex 的沙箱会报 `bwrap: loopback: Failed RTM_NEWADDR`。给 Codex 自带的 `bwrap` 加一份放行 `userns` 的 AppArmor 配置，不要关掉沙箱。
- 测试 Zone 用自签证书时，给 daemon 设 `SSL_CERT_FILE`，在配置里填 `ca_file`。执行器会继承这个变量，所以文件里要同时有系统的公共根证书，否则 Claude Code 连不上自己的服务。`address` 是没有 DNS 时的 Zone 地址。

## 执行

```sh
node preflight.mjs --config /secure/vibe/config.json
node run.mjs --config /secure/vibe/config.json
node run.mjs --config /secure/vibe/config.json --run aiws-20261227-0a1b2c --write
```

第一条只读检查登录、预装模板、每台设备的系统和工具、两个仓库的权限。第二条列出将要做的事。第三条依次还原验证机、预检、写入本轮的 Issue 和 PR、跑全部用例，最后把写入步骤再跑一遍确认数量不变。预检不过就停，不会把缺设备、缺凭据记成跳过。可以用 `--cases=K01,K03` 只跑一部分。V 组依赖前一个用例留下的状态，要从 V01 按顺序跑。用同一个 `--run` 可以接着跑，便于排查。只有全部用例在同一次 `run.mjs` 里通过，且操作记录完整、无重复编号，`counts_as_acceptance` 才是 `true`。

V02 和 K04 要等两到三个定时周期（最短 5 分钟）。真实执行器每次可能要几十分钟，整轮按一天安排。

归档在 `<archive>/<运行编号>/`，权限 0600：

- `report.md`、`report.json`：每个用例是通过、失败、阻断还是未跑，环境版本，工作区和需求编号，宏版本，发起者，命令授权和操作编号，提交，GitHub 链接，恢复演练和第二轮数量。
- `preflight.json`、`seed.json`、`state.json`、`devices-state.json`：过程记录。`*-runs.json` 是 AIWS 的运行记录，`flow-github.json` 是 GitHub 上的结果。
- `playwright-*`：失败时的截图和 trace。trace 含登录会话，不要外传。

单独重出报告：`node report.mjs --config … --run …`。

## 回收

```sh
node reclaim.mjs --config /secure/vibe/config.json --run aiws-20261227-0a1b2c
node reclaim.mjs --config /secure/vibe/config.json --run aiws-20261227-0a1b2c --write
```

只关闭标题或分支带本轮编号的 Issue 和 PR，删除 GitHub、OOD1 和开发机上本轮的分支和工作树，再还原验证机。工作树里没有提交的改动会一起删掉。链接保留在 `reclaimed.json`。工作区留着供查看，要删时由主人在 Desktop 里删。虚拟机和设备登记由你自己删除：设备在“设置 → Agent”里移除。

## 彩排

没有测试组织或执行器登录时，可以先用替身走通流程，**结果不算验收**，报告会注明。`rehearsal/install.sh` 给一台机器装上按脚本回答的 `codex` 和 `claude`，后面带 `组织/仓库=分支` 参数时另装一个把状态存在本机的 `gh` 和两个裸仓库。Windows 用 `rehearsal/install.ps1`。真正的程序还在时脚本拒绝安装。

在配置里加：

```json
"rehearsal": {
  "note": "gh, Codex and Claude Code are stand-ins",
  "answers": { "linux": ["ssh", "dev@linux.example.org", "answer"] }
}
```

`answers` 是把下一次的回答交给那台设备的命令，`linux`、`windows`、`macos`、`spare` 各一条。`workbench-app`、`workbench-sdk` 之外，设备、Zone、提交和浏览器操作都是真的。

改做真实验收前先卸掉替身，再装真正的程序并登录：

1. 每台开发机删掉 `/usr/local/bin/codex`、`/usr/local/bin/claude` 和 `/usr/local/bin/answer`。Windows 删掉 `rehearsal/install.ps1` 写进去的同名文件。
2. OOD1 把 `/usr/bin/gh` 换回真正的 `gh`，并去掉运行账号 git 配置里指向 `~/.aiws-rehearsal/origin/` 的 `insteadOf`。
3. 从配置里删掉 `rehearsal`，把 `github` 换成测试组织的仓库。

配置里没有 `rehearsal` 而设备上还有替身时，预检不通过。
