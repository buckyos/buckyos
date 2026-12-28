# 搭建开发环境

这篇讲怎么准备 BuckyOS 的开发环境，写给两类读者。一类是第三方应用开发者，需要一个能安装应用的 Zone、`buckyos` 命令行工具和 SDK。另一类是 BuckyOS 的贡献者，要从源码构建、安装并运行一个开发用的 Zone。读完你会知道：各个平台要装什么，构建、启动、检查、停止分别用哪条命令，以及哪些命令会清掉配置和数据。

## 先选一条路

BuckyOS 的应用装在 Zone 里运行。Zone 是用户拥有的逻辑云，由属于同一个所有者的一组设备组成。最小的 Zone 只有一台设备，它同时是 OOD（Owner Online Device，承载 system-config、调度器等核心服务的节点）。

| 你要做的事 | 需要准备 |
| --- | --- |
| 开发应用 | 一个你有管理员权限的 Zone；`buckyos` CLI；SDK（npm 包 `buckyos`） |
| 修改 BuckyOS 本身 | 完整的构建工具链；从源码构建并启动的开发 Zone |

只开发应用时不必从源码构建 BuckyOS。但移植 Docker 应用需要一个能运行容器的 Zone，选 Zone 的时候要注意这一点。

## 准备一个能安装应用的 Zone

### BuckyOS Desktop

BuckyOS Desktop 是装在 Mac、Windows 上的桌面应用，它本身就是一个单节点的 Zone，安装包从 BuckyOS 的发布页面下载。安装并激活之后，打开浏览器里的 BuckyOS 桌面（也是控制面板），进入“应用服务 › 添加应用”，在“选择应用包”里选择 `.pikg` 文件就能安装应用，也可以把文件拖进去。在“文件”里打开一个 `.pikg` 文件，同样会弹出安装对话框。

BuckyOS Desktop Lite 不运行容器。它只能添加静态网页应用，以及你自己写的、用 Deno 运行的脚本应用；不支持 Docker 应用、Python 脚本应用和别人写的脚本应用。

### 源码开发 Zone

在 Linux 开发机上从源码启动的 Zone 最适合调试。用 `dev` 配置组启动后，不需要手工激活，预设如下：

| 项 | 值 |
| --- | --- |
| Zone 域名 | `test.buckyos.io` |
| 所有者 | `devtest` |
| 密码 | `bucky2025` |

公共 DNS 把 `test.buckyos.io` 和 `*.test.buckyos.io` 都解析到 `127.0.0.1`。所以在开发机的浏览器里直接打开 `http://test.buckyos.io` 就能进入桌面，装好的应用也能用 `http://<应用名>.test.buckyos.io` 访问，不用改 hosts。Zone 跑在虚拟机里时，要在虚拟机里访问，或者自己配置宿主机的解析和转发。

搭建步骤见下文“从源码构建 BuckyOS”。

### 已有的 Zone

任何你有管理员权限的 Zone 都能用来测试，因为只有 Zone 管理员能安装应用。不建议拿日常使用的 Zone 调试：开发阶段的包没有签名，安装时的安全等级是“无签名（开发）”。

## 安装 CLI 和 SDK

`buckyos` CLI 和 TypeScript SDK 在同一个 npm 包 `buckyos` 里。CLI 用来初始化应用项目、构建和打包 PIKG（BuckyOS 的包格式，`.pikg` 文件），以及安装和管理应用；SDK 是应用代码里 `import` 的库。

在应用项目里安装它：

```bash
npm install buckyos
npx buckyos --version
```

这一步要求 Node.js 22.13 或更高版本。装了 BuckyOS 的节点上还有一份系统自带的 CLI，位于 `$BUCKYOS_ROOT/bin/buckyos`（默认是 `/opt/buckyos/bin/buckyos`）。它自带 Deno 运行时，不依赖 Node.js，版本跟着系统走，可能和 npm 上的最新版差一点。

CLI 的命令按模块组织，`buckyos --help` 列出全部模块。开发应用时最常用这几个：

| 模块 | 用途 |
| --- | --- |
| `pikg` | `init` 生成包配置，`doctor` 检查环境与配置，`build` 和 `pack` 打包，`info` 查看包，`sign` 签名 |
| `app` | 应用生命周期：`fetch`、`install`、`status`、`list`、`uninstall`、`rollback` 等 |
| `auth` | `whoami` 显示当前身份 |
| `config` | 管理 profile，也就是连哪个 Zone、用什么协议 |
| `task` | `task wait <id>` 继续等待一个后台任务 |

输出默认是 JSON，加 `--output table` 或 `--output text` 可以换成适合阅读的格式。默认超时是 30 秒，安装 Docker 应用这类慢操作要加 `--timeout 10m`。`--profile`、`--output`、`--timeout`、`--input` 这类全局参数要写在模块名前面，写在命令后面会报 `UNKNOWN_OPTION`。

### 让 CLI 连上 Zone

CLI 要知道连哪个 Zone、以谁的身份连。Zone 写在 profile 里。profile 文件放在 `~/.buckyos_tool/profiles/` 下，用环境变量 `BUCKYOS_TOOL_CONFIG_DIR` 可以换目录。`config set --profile-name` 不会新建 profile 文件，要先建一个空的：

```bash
mkdir -p ~/.buckyos_tool/profiles
[ -f ~/.buckyos_tool/profiles/dv.json ] || echo '{"schema_version":1}' > ~/.buckyos_tool/profiles/dv.json
npx buckyos config set zone --value test.buckyos.io --profile-name dv
npx buckyos config set default_protocol --value http:// --profile-name dv
```

CLI 默认用 HTTPS 连 Zone。源码开发 Zone 的证书由测试 CA 签发，系统不信任，所以要把默认协议设成 `http://`；不设的话，请求会以 `SERVICE_UNAVAILABLE` 失败。

身份按下面的顺序选取，先找到哪个就用哪个：

1. 命令行参数 `--session-token`；
2. 环境变量 `BUCKYOS_APPCLIENT_SESSION_TOKEN`；
3. 命令行参数 `--session-token-file`；
4. `--identity` 或 profile 里指定的身份文件；
5. 本机找到的身份文件：`~/.buckyos` 下的用户身份，或者在节点上运行时节点自己的设备身份。设备身份需要在终端里确认，非交互执行时加 `--yes`，适合只读查询；
6. Zone 打开了开发者模式时，`~/.buckycli` 下的开发者身份；
7. 交互式输入密码登录，得到一张普通的控制面板会话。

前六条都没有命中，而且是非交互执行时，返回 `AUTH_REQUIRED`。

注意第 2 条排在第 3 条前面：设置了 `BUCKYOS_APPCLIENT_SESSION_TOKEN` 时，`--session-token-file` 不起作用。

### 用私钥登录

在自己的开发机上，推荐用私钥登录。私钥放在当前用户的主目录下，`<DID 目录名>` 由 DID 得出，例如 `did:bns:alice` 是 `alice.bns.did`，`did:web:example.com` 是 `example.com`：

```text
~/.buckyos/local/identity/<DID 目录名>/did.json
~/.buckyos/security/<DID 目录名>/authentication.private.pem
```

- `did.json` 的 `id` 是你的 DID，`name` 是你在 Zone 里的用户名，两项都要有。
- 私钥是 Ed25519 的 PKCS#8 PEM，必须和 Zone 里登记的公钥是一对。把它的权限设成只有自己能读：`chmod 700 ~/.buckyos/security`，`chmod 600` 私钥文件。
- 私钥只在本机签名，发给 Zone 的是一份 60 秒内有效、只能用一次的登录声明。不要把私钥拷到公共服务器、OOD 或 CI 上。
- 本机时钟要准。比 Zone 慢两分钟以上时，登录声明到达时已经过期，登录会被拒绝。

```bash
npx buckyos --profile dv --identity alice auth whoami
```

应当显示 `principal_kind` 为 `user`、`appid` 为 `buckycli`、`auth_method` 为 `assertion`。这样得到的会话只有 180 秒，不能刷新；CLI 在到期前用同一把私钥重新登录，长时间运行的命令和 `--cli` 交互模式都不受影响。重新登录失败时命令直接结束，不会换成别的账号。

管理员用私钥登录，安装时不再问密码。下面两件事也只有这种会话能做，密码会话加上 sudo 也不行：

- `--policy`（例如 `--policy local-developer`，开发时用新内容覆盖同一版本）；
- `aiws library install`（把 aiws 包直接装进自己的库）。

### 用密码登录

没有私钥时，CLI 会问用户名和密码。查看、预检和日常操作不需要再确认；安装、升级、卸载这类要 sudo 的操作，CLI 在提交时再问一次密码，确认只对这一次提交有效。没有私钥也能装本地包和 aiws 包，用普通的安装命令就行：

```bash
npx buckyos --profile dv app fetch ./hello.pikg --plan ./hello.json
npx buckyos --profile dv app install ./hello.pikg --plan ./hello.json
```

每条命令都单独登录一次。要连着执行几条时，用 `npx buckyos --profile dv --cli` 进入交互模式，只登录一次，但每次安装仍要确认密码。

节点上自动选中的设备身份可以查看和预检，不能安装：预检结果的 `blockers` 里会有 `session_not_allowed`。设备没有密码，要换成自己的用户身份。

### 在脚本里用密码

脚本里不能交互输入密码，`--yes` 也不代替密码：密码会话在非交互执行时遇到要 sudo 的操作，返回 `SUDO_REQUIRED`。在源码开发 Zone 上，可以用预设管理员的密码，向 verify-hub（统一登录、签发会话令牌的服务）换一个控制面板的 sudo 会话令牌，存成文件交给 CLI：

```bash
node --input-type=module <<'JS'
import { writeFileSync } from 'node:fs';
import { buckyos } from 'buckyos/node';
const nonce = Date.now();
const rpc = new buckyos.kRPCClient('http://test.buckyos.io/kapi/verify-hub', null, nonce);
const { session_token } = await rpc.call('sudo_by_password', {
  username: 'devtest', password: buckyos.hashPassword('devtest', 'bucky2025', nonce),
  target: { kind: 'system', service_id: 'control-panel' }, login_nonce: nonce,
  expires_in_secs: 1800,
});
if (!session_token) throw new Error('login failed');
writeFileSync('.dv-session-token', session_token, { mode: 0o600 });
JS
npx buckyos --profile dv --session-token-file ./.dv-session-token auth whoami
```

`auth whoami` 只在本地解析令牌，应当返回 `principal` 为 `devtest`、`appid` 为 `control-panel`。`expires_in_secs` 是令牌的有效期，最长 1800 秒（30 分钟），不写时是 3 分钟。sudo 会话令牌不能刷新，过期后重新执行上面的片段。把 `.dv-session-token` 加进 `.gitignore`。这个做法只适合本地开发 Zone，不要用在保存真实数据的 Zone 上。

每次重试都要重新调用 `Date.now()`，用同一个毫秒值计算密码摘要并填写 `login_nonce`。密码登录和 sudo 允许请求时间与 verify-hub 的时间相差最多 8 小时。如果错误的 `data.detail` 是 `login_nonce_too_old`（请求时间落后）或 `login_nonce_in_future`（请求时间超前），检查本机和服务端节点的时间同步设置。

这个令牌是控制面板的会话，不是私钥登录的会话，所以有几处限制：

- `app install`、`app uninstall` 等命令可以用；
- 带 `--policy` 时以 `POLICY_NOT_ALLOWED` 拒绝，测试新包请递增版本号；
- `aiws library install` 以 `session_not_allowed` 拒绝，改用 `app install`；
- 到期后返回 `SESSION_EXPIRED`，CLI 不会替你换一张。

另外，非交互执行（`--non-interactive`，或者输入不是终端）时，凡是要确认的操作都要加 `--yes`：安装、升级、回滚、卸载，覆盖已有的安装计划文件，以及使用设备身份。不加时返回 `CONFIRMATION_REQUIRED`。

## 从源码构建 BuckyOS

这一节写给要修改 BuckyOS 本身的贡献者，也适合想在 Linux 上搭一个完整开发 Zone 的应用开发者。

只想在 Linux 上构建、打包和检查产物，可以直接看[在 Linux 上构建 BuckyOS 全部产物](dev-linux-build.md)。其中的构建步骤可以在没有安装 BuckyOS 的机器上执行。

开发 Windows 版时，官方推荐在 Windows 上完成构建、调试和测试，尤其是涉及安装器、桌面集成或 WSL 容器的改动。日常使用 Linux 的开发者也可以[在 Linux 上交叉编译 Windows x64 Lite 开发包](dev-windows-cross-build.md)，把 ZIP 交给 Windows 真机或虚拟机验证。选这条路径时，请按该文的步骤准备源码和工具链。

### 获取源码

把下面两个仓库克隆到同一个父目录：

```bash
git clone --branch main https://github.com/buckyos/buckyos.git
git clone --branch main https://github.com/buckyos/cyfs-gateway.git
```

cyfs-gateway 是 BuckyOS 的网关程序，在单独的仓库里，要单独构建。需要修改 SDK 或 CLI 时，再在同一父目录克隆 `buckyos-websdk`。没有这个目录时，构建会直接使用 npm 上发布的 `buckyos@latest`。

### 依赖

| 依赖 | 用途 |
| --- | --- |
| Rust（stable） | 内核与系统服务 |
| 当前平台的 C/C++ 工具链、CMake | 原生依赖；AiWorkspace 用到的 libopus 从源码编译 |
| Python 3.12+、`uv` | 构建和启动脚本。`uv run` 会按仓库根目录的 `pyproject.toml` 自动准备 `buckyos-devkit`，不用手工建虚拟环境 |
| Node.js、npm、pnpm | Web 界面与 SDK |
| Deno | SDK/CLI 分发包 |
| Docker（Windows 上可用 WSL containers 代替） | 运行容器应用 |

构建 BuckyOS 的 CI 使用 Node.js 24、pnpm 10.13.1 和 Deno 2.9.2，拿不准版本时按这个装。`buckyos-websdk` 的 `package.json` 用 `packageManager` 字段另外指定了 pnpm 版本（目前是 11.18.0），从源码构建 SDK 时以它为准。

仓库根目录的 `devenv.py` 会按当前平台安装这些依赖。先加 `--dry-run` 看它要执行哪些命令，再正式运行：

```bash
python3 devenv.py --dry-run
python3 devenv.py
```

它还接受 `--skip-docker`（不装容器运行时）、`--skip-cross-tools`（不装 Linux 交叉编译工具）、`--skip-buckyos-dir`（不准备 `/opt/buckyos`）、`--skip-msvc`（Windows 上不装 Visual Studio Build Tools）。

没有 sudo，或不想让脚本改系统，用 user mode：只装能装在用户目录下的工具，其余（系统包、Docker、`/opt/buckyos`、低端口的 `setcap`）只列出需要管理员执行的命令。`--doctor` 只检查环境，什么都不改：

```bash
python3 devenv.py --user
export BUCKYOS_ROOT="$PWD/.dev_buckyos"
python3 devenv.py --doctor
```

各平台的差别：

- Linux：用发行版的包管理器（apt、dnf、yum、pacman 或 zypper）装编译工具、CMake、OpenSSL、clang 和 unzip；没有 Node.js 时装 Node.js 24（已有的版本不动）；装 rustup、uv、Deno，尽量装上 Docker；通过 corepack 启用 pnpm；添加 musl 交叉编译目标和工具链；创建 `/opt/buckyos` 并把属主改成当前用户。想不用 sudo 运行 Docker，要把自己加进 docker 组并重新登录。
- macOS：用 Homebrew 装 `git wget pkgconf cmake openssl@3 python@3.12 node pnpm rustup uv deno`、Docker Desktop 和 musl 交叉编译工具，并准备 `/opt/buckyos`。
- Windows：用 winget 装 Git、Python、Node.js LTS、pnpm、rustup、uv、Deno、CMake、Visual Studio 2022 Build Tools 和 LLVM。装好后确认 Python 是 3.12 或更高。容器运行时默认装 WSL，用 WSL containers，也可以改用 Docker Desktop，见下文“Windows 与 WSL containers”。

`devenv.py` 跑完后，新开一个终端再做后面的步骤。在 Linux 上，uv 和 Deno 装在当前用户的主目录下（`~/.local/bin`、`~/.deno/bin`），安装程序把这两个目录写进了 shell 的配置文件，但运行 `devenv.py` 的那个终端的 `PATH` 不会变，接着执行下一步会报 `uvx: command not found`。Windows 上 winget 装的软件同样要新开终端才能找到。

### 构建并安装 cyfs-gateway

从 `buckyos` 仓库根目录出发：

```bash
cd ../cyfs-gateway/src
uvx --from "buckyos-devkit @ git+https://github.com/buckyos/buckyos-devkit.git@main" buckyos-build
uvx --from "buckyos-devkit @ git+https://github.com/buckyos/buckyos-devkit.git@main" buckyos-install --app=cyfs-gateway
cd ../../buckyos/src
```

只构建 `buckyos` 仓库不会生成网关的可执行文件，所以第一次一定要做这一步。之后网关代码有更新时再重复。

`--app=cyfs-gateway` 只安装网关，装到运行时目录（默认 `/opt/buckyos`）。网关仓库里还有 SN 使用的 `web3-gateway`，不加 `--app` 时会一起安装到 `/opt/web3-gateway`；普通用户不能在 `/opt` 下建目录，命令会以 `PermissionError` 结束。开发 Zone 用不到它。

### 构建 BuckyOS

下面的命令都在 `buckyos/src` 下执行：

```bash
uv run buckyos-build.py
```

`buckyos-build.py` 先准备 SDK/CLI 分发包（包含 Deno 运行时），再调用 `buckyos-devkit` 的 `buckyos-build`。同级有 `buckyos-websdk` 目录时从源码构建 SDK，构建失败就中止，不会退回发布包；没有这个目录时下载 npm 上的 `buckyos@latest`。不要直接运行 devkit 的 `buckyos-build`，那样会跳过分发包这一步，之后 `start.py` 会因为找不到 `rootfs/libexec/buckyos-tool/` 里的分发包而拒绝启动。

构建产物汇总到 `src/rootfs`。`buckyos-build.py` 不会更新已经安装的系统，要用下一步的 `start.py` 把产物复制到运行时目录。

常用的构建参数：

| 参数 | 作用 |
| --- | --- |
| `--skip-web` | 跳过 Web 模块，仍会准备 SDK/CLI |
| `-s <module>...` | 只构建指定的模块，可以写多个，模块名取自 `src/bucky_project.yaml` |
| `amd64`、`aarch64` | 交叉构建 Linux musl 目标 |

SDK 源码在别处时，用环境变量 `BUCKYOS_SDK_TOOL_SOURCE` 指定位置，`BUCKYOS_SDK_TOOL_DENO` 指定 Deno。发布构建使用预构建的分发包，这时 `BUCKYOS_SDK_TOOL_ARTIFACT`、`BUCKYOS_SDK_TOOL_RELEASE_MANIFEST`、`BUCKYOS_SDK_TOOL_SBOM`、`BUCKYOS_SDK_TOOL_DENO` 四个变量必须一起设置。

### 第一次启动：全新安装

Agent 和脚本应用运行在工作镜像 `paios/aios` 里，BuckyOS 不会自己拉取它。第一次启动前先把它拉到本机：

```bash
sudo docker pull paios/aios:latest-amd64     # ARM64 上是 latest-aarch64
```

在 Linux 上 `node_daemon` 以 root 运行，用 `sudo docker` 拉取就够了，不用把自己加进 docker 组。在 macOS 上先启动 Docker Desktop，命令前面不加 `sudo`。没有这个镜像系统也能启动，但预装的脚本应用和之后创建的 Agent 部署不了，`start.py` 会在结尾打印缺少的镜像和拉取它的命令。装 Lite 版时跳过这一步。

```bash
uv run start.py --all
uv run check.py --wait 60
```

刚启动的系统要十几秒才能把各个服务拉起来，`--wait 60` 让检查最多等 60 秒。

`--all` 是全新安装，不是重启。它按 `src/bucky_project.yaml` 的 `clean_paths` 删除运行时目录下的 `etc/`、`logs/`、`local/`、`security/`、`data/var/` 和 `data/cache/`，重新复制所有模块，再用 `dev` 配置组生成配置。身份、设备配置和日志都会重建，没有备份。`etc/devenv.json`（本地镜像覆盖）会保留。

`data/`（包括用户文件 `data/home/`、服务数据 `data/srv/`）和 `storage/` 默认保留，旧数据会带进新 Zone。

要从空 Zone 开始，用 `uv run start.py --all --wipe-data`。`--wipe-data` 只能和 `--all` 或 `--reinstall` 一起用，**会永久删除本机的 Zone 数据和迁移备份**，本次启动跳过数据迁移。

- 清空运行时目录下的 `data/`、`storage/`、旧版 `var/`、`cache/`、`tmp/`、`bin/applist.json`、`migrate-backups/` 和 `.node-updater/`。Named Store 的数据库、WAL、对象和文件块都会删除。安装器会补回默认的 `storage/named_store.json`，服务启动后会创建新的分片。
- 容器版按 `storage/apps/<runtime_key>/` 删除对应的应用实例卷，包括安全模式的卷。共享工具卷和没有对应目录的卷保留。
- 不跟随软链接删除外部文件。单独配置在上述目录之外的 Named Store、手工导出到外部的备份不在清理范围内。

运行时目录在 macOS 和 Linux 上默认是 `/opt/buckyos`，在 Windows 上是 `C:\buckyos`，用环境变量 `BUCKYOS_ROOT` 可以改。

`--all` 默认装完整版。加 `--edition lite` 装 Lite 版：不运行容器，只能装静态网页应用和自己的 Deno 脚本应用，也不需要 Docker。在没有容器运行时的 macOS、Windows 开发机上用 Lite 版。

想走正式的激活流程，用另一个配置组：

```bash
uv run start.py --reinstall release
```

`--reinstall <配置组>` 同样是全新安装，但不保留 `etc/devenv.json`。上面的命令生成一个连 `buckyos.ai` 环境、尚未激活的系统，用浏览器打开 `http://127.0.0.1:3182` 完成激活。`nightly` 配置组连 `buckyos.io` 环境。其余配置组（`vmtest`、`alice.ood1` 等）用于自动化测试，定义在 `src/make_config.ts` 和 `src/devenv_config.ts`。

仓库根目录还有一个 `build.py`，把上面所有步骤串成一条命令：检查并拉取系统用到的 Docker 镜像（`paios/aios` 等），克隆缺少的 `cyfs-gateway` 和 `BuckyOSApp` 仓库，构建并安装 BuckyOS 和网关，执行 `start.py --all`，最后运行检查。它同样会做一次全新安装。

### 日常更新与重启

| 目的 | 命令（在 `buckyos/src` 下） |
| --- | --- |
| 构建 | `uv run buckyos-build.py` |
| 把最新的构建产物装上并重启 | `uv run start.py` |
| 只重启，不更新文件 | `uv run start.py --skip-update` |
| 检查状态 | `uv run check.py` |
| 停止 | `uv run stop.py` |

不带参数的 `start.py` 先调用 `stop.py` 停掉正在运行的系统，再用构建产物覆盖已安装的模块，把已有数据转换到这个版本的格式，最后启动 `node_daemon`（每个节点上负责把本机收敛到目标状态的进程）。它不会自动构建，也不会重建配置。

转换数据用的是安装包里的 `node_updater migrate`，格式和上次转换时相同就跳过。被转换的数据库，原件留在运行时目录的 `migrate-backups/<时间>/` 下，显式使用 `--wipe-data` 时才会清除。数据无法转换时保持原样，`start.py` 打印原因并退出，不启动系统；加 `--skip-migrate` 可以跳过转换直接启动，这时服务可能拒绝读取旧格式的数据。

各平台的启动方式不同：

- Linux：文件以当前用户的身份更新，清空数据、运行 `node_updater migrate` 和启动 `node_daemon` 通过 `sudo` 以 root 执行。未加 `--wipe-data` 时，重装会保留 `.node-updater/` 和 `migrate-backups/` 的属主。`.node-updater/` 必须属于 root 或运行时目录的属主，否则迁移程序拒绝启动。当前用户需要运行时目录的写权限和 sudo 权限。不要用 `sudo` 包住整个脚本，否则仓库里会留下属主是 root 的文件。
- macOS：在图形会话里，`start.py` 为当前用户注册并启动 LaunchAgent `com.buckyos.runtime`；在 sudo 或 SSH 会话里，退回直接启动进程，这时没有桌面相关的能力。
- Windows：在 PowerShell 里运行同样的命令。

如果这台机器上的 BuckyOS 由 systemd 托管，先用 `systemctl` 停掉它再更新，`stop.py` 不会关掉 systemd 的自动重启。源码开发和 BuckyOS Desktop 测试要用不同的机器或环境，否则会争用同一个运行时目录和端口。

`start.py` 不拉取 `paios/aios`、`paios/exttool` 等系统镜像，缺失时只打印 `docker pull` 的提示。

### 检查状态

```bash
uv run check.py
```

在仓库根目录也可以运行 `uv run src/check.py`。它根据 `etc/node_identity.json` 判断节点是否已激活，然后检查进程和端口：

- 进程：`node_daemon`、`cyfs_gateway`、`system_config`、`scheduler`、`verify_hub`、`control_panel`、`workflow`；
- 端口：80、3180、3200、3300、4020、4070。未激活时改为检查激活页的 3182。

输出开头的 `Overall Status` 给出总体状态，有任何一项失败（`FAIL`）时退出码为 1。`control_panel`、`workflow` 没有运行，或 4020、4070 端口不通，只算警告。在 Linux 上以普通用户运行时，看不到 root 进程占用的是哪个端口，端口一栏会显示 `WARN ... is reachable`，总体状态是 `Running With Warnings`，退出码为 0。只要端口可达，这是正常的。

系统刚启动时服务还没有全部起来，这时检查会报 `Booting` 或 `Abnormal`。加 `--wait <秒数>`，只要还有失败项就每 2 秒重新检查一次，直到全部通过或超过这个时间，只打印最后一次的结果。

服务日志在 `$BUCKYOS_ROOT/logs` 下。

### 停止

```bash
uv run stop.py
```

`stop.py` 按进程名和记录的进程号结束 BuckyOS 的进程，在 macOS 上卸载 LaunchAgent（因此不会被自动拉起），删除名字以 `buckyos-app-` 开头的应用容器，在非 Windows 平台上停掉 `devtest-*` 容器。在 Linux 上以普通用户运行时，它通过 `sudo` 重新执行自己。Lite 版不调用 Docker。

## Windows 与 WSL containers

Windows 上的 `node_daemon` 可以通过 `wslc.exe` 直接管理 Linux 容器，不需要 Docker Desktop，也不需要在 WSL 里装发行版或 Docker Engine。应用包仍然用 Docker 镜像。

要求 Windows 11、打开硬件虚拟化，以及带 `wslc.exe` 的 WSL（2.9.3 或更高）。在管理员 PowerShell 里执行，按提示重启：

```powershell
wsl --install --no-distribution
wsl --update
wsl --version
wslc version
wslc run --rm hello-world
```

找到 `wslc.exe` 时优先用它，查找范围是 `PATH` 和 `%ProgramFiles%\WSL\wslc.exe`；找不到时用 Docker。可以在启动 BuckyOS 的同一个 PowerShell 里显式选择：

```powershell
$env:BUCKYOS_CONTAINER_RUNTIME = "wslc"   # 或 "docker"
uv run src/start.py --skip-update
```

`stop.py` 读取同一个变量。使用时注意：

- WSLC 的镜像、容器和卷跟调用它的 Windows 用户和权限级别绑定。`node_daemon`、导入镜像、`stop.py` 要用同一个用户、同样的管理员级别运行，否则互相看不到。
- 不要在有容器运行时切换运行时，先用原来的运行时停掉。两个运行时的镜像和卷分开保存。
- 容器通过 `host.wslc.internal` 访问 Windows 宿主，这个名字会写进容器的环境变量 `BUCKYOS_HOST_GATEWAY`。WSLC 默认把容器端口只绑定在 Windows 的回环地址上，BuckyOS 没有另外指定地址。
- 基于 Alpine（musl）的镜像在 WSLC 里解析不了 `host.wslc.internal`，基于 glibc 的镜像（如 Ubuntu）没有这个问题。

目前在 WSLC 上验证过容器的启动、状态查询、镜像加载、路径绑定、命名卷持久化和 `stop.py` 清理；完整的 Windows 安装、Zone 激活和 Agent 对话还没有做过端到端验证，遇到问题请反馈。

## 对应实现

- `devenv.py`：各平台依赖安装脚本
- `build.py`：一条命令完成依赖检查、构建、全新安装和检查
- `pyproject.toml`：Python 版本要求与 `buckyos-devkit` 依赖
- `src/buckyos-build.py`：构建入口，先准备 SDK/CLI 分发包
- `src/tools/windows_dev/build.py`：在 Linux 上交叉编译 Windows x64 Lite 开发包
- `src/tools/prepare_sdk_tool_distribution.py`：SDK/CLI 分发包，没有本地 SDK 源码时用 `buckyos@latest`
- `.github/workflows/build-linux.yml`：CI 使用的 Node.js、pnpm、Deno 版本
- `src/buckyos-install.py`：调用 devkit 的安装命令
- `src/start.py`：停止、更新、转换数据、启动；`--all`、`--reinstall`、`--wipe-data`、`--edition`、`--skip-migrate`
- `src/stop.py`：停止进程与应用容器
- `src/check.py`：激活、进程、端口检查；`--wait`
- `src/bucky_project.yaml`：模块映射、`clean_paths`、`data_paths`
- `src/make_config.ts`、`src/devenv_config.ts`：配置组
- `src/product/full.json`、`src/product/lite.json`：完整版与 Lite 版的能力
- `src/kernel/buckyos-api/src/product.rs`：Lite 版对应用类型的限制（只允许自己的 Deno 脚本应用）
- `src/kernel/node_daemon/src/wslc.rs`：容器运行时的选择与 `wslc.exe` 的查找
- `src/kernel/node_daemon/src/app_loader.rs`：WSLC 的宿主地址
- `src/frame/desktop/src/app/app-service/pages/InstallWizard.tsx`：桌面里的安装向导
- `../buckyos-websdk/cli/core/auth.ts`：CLI 的身份选择顺序
- `../buckyos-websdk/cli/core/config.ts`：profile、全局参数、默认协议与超时
- `src/kernel/verify_hub/src/main.rs`：`sudo_by_password` 与 sudo 令牌的有效期
- `../cyfs-gateway/src/bucky_project.yaml`：网关的构建与安装配置

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [第三方应用开发：从 HTTP Server 到本地 DV 测试](../../design/sdk/app-dev-quickstart.md)
- [Windows 上使用 WSL containers](../../design/windows_wslc.md)
