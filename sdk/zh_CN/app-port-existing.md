# 移植已有应用

很多自托管的服务端程序已经以 Docker 镜像的形式发布。把这样的程序装进 BuckyOS，不需要重写：写一份应用元数据，说明程序监听哪个端口、数据放在哪里，再把镜像打成 PIKG 包即可。这篇写给手里有一个现成服务端程序、想让它在 Zone 里运行的开发者，讲移植时要做的判断和改动：包配置、端口与入口、数据目录与持久化、环境变量、Zone 统一登录，以及打包、安装和升级。开始之前，请按[搭建开发环境](dev-environment.md)准备好 Zone 和 `buckyos` CLI。

## 移植前先确认

- Zone 要能运行容器。Linux 上的完整版可以；Windows 上可以用 WSL containers；BuckyOS Desktop Lite 不运行容器，装不了这类应用。
- 程序以 HTTP 提供服务。网关按域名把请求转给容器，HTTPS 由网关处理，程序本身用明文 HTTP 即可。
- 每个用户装的是自己的一份。同一个应用被两个用户安装，就是两个应用实例、两个容器、两份数据，互不相通。适合个人使用的程序移植起来最顺；本来就为多人设计的程序，可以由一个用户安装，再在应用的“访问范围”里加上其他人。
- 容器会被重建。node-daemon 每次启动应用都先删除旧容器，再用镜像重新创建，重启和升级都是这样。写在容器文件系统里、不在挂载目录中的东西都会丢失。

```mermaid
flowchart LR
    B[浏览器] -->|"应用域名"| G[网关]
    G -->|登录检查| G
    G -->|"节点端口 → 容器的 inner_port"| C[应用容器]
    C -->|"$BUCKYOS_DATA_DIR"| D[(节点上的数据目录)]
    C -.->|"可选：kRPC，经宿主网关"| S[系统服务]
```

## 示例：把一个镜像打包成应用

下面用仓库里的测试样例 `test/app_installer_test/pikg_samples/docker/` 演示。它的镜像基于 busybox，启动后在容器的 80 端口提供一个网页。

### 1. 在本机构建镜像

新建一个项目目录，把样例的 `image/` 目录（`Dockerfile` 和 `entrypoint.sh`）复制进来，再构建镜像：

```bash
mkdir hello-docker && cd hello-docker
npm init -y && npm install buckyos
cp -r <buckyos 仓库>/test/app_installer_test/pikg_samples/docker/image ./image
docker build -t local/hello-docker:0.1.0-amd64 ./image
```

镜像要在本机存在。`buckyos pikg` 只读取本机的镜像，不会从镜像仓库拉取；安装时，镜像随包一起传到 Zone，节点从包里载入，Zone 也不需要访问任何镜像仓库。建议每个版本用不同的标签。

### 2. 生成包配置

```bash
npx buckyos --non-interactive pikg init . --name hello-docker --owner did:bns:devtest \
  --kind docker --source local/hello-docker:0.1.0-amd64
```

`--source` 是本机镜像的名字。`pikg init` 读取镜像的架构，生成对应的子包：x86_64 镜像是 `amd64_docker_image`，ARM64 镜像是 `aarch64_docker_image`。生成的 `dapp_meta/pikg.json`：

```json
{
  "schema_version": 1,
  "output_dir": "../dapp_dist",
  "pikg_file": "hello-docker-0.1.0.pikg",
  "sub_pkgs": {
    "amd64_docker_image": {
      "selector": { "os": "linux", "arch": "x86_64" },
      "required": true,
      "source": { "type": "docker-image", "image": "local/hello-docker:0.1.0-amd64" }
    }
  }
}
```

要同时支持两种架构，就分别构建两个镜像，在 `sub_pkgs` 里再加一个 `aarch64_docker_image`，`selector` 的 `arch` 写 `aarch64`。节点按自己的架构选用子包，没有对应架构的子包时，应用在这个节点上起不来。在 Apple Silicon 的 Mac 上构建 x86_64 镜像，要给 `docker build` 加 `--platform linux/amd64`。

### 3. 声明服务入口

`pikg init` 生成的 `app.json` 里 `service_config_tips` 是空的，要补上服务入口：

```json
{
  "schema_version": 1,
  "did": "did:bns:hello-docker.devtest",
  "name": "hello-docker",
  "version": "0.1.0",
  "owner": "did:bns:devtest",
  "author": "did:bns:devtest",
  "show_name": "Hello Docker",
  "categories": ["dapp"],
  "permissions": [],
  "selector_type": "single",
  "service_config_tips": {
    "service_endpoints": {
      "www": {
        "protocol": "http",
        "inner_port": 80,
        "required": true,
        "expose": { "route": { "type": "web" }, "scope": "", "allow_guest": false }
      }
    }
  }
}
```

`categories` 为 `["dapp"]` 表示带服务进程的应用；`selector_type` 为 `single` 表示应用实例只运行一份。入口的 `required`，以及 `expose` 里的 `scope`、`allow_guest`，即使取默认值也要写出来，`scope` 没有特别的范围时写空字符串：省略了它们，`pikg build` 能通过，但安装会在校验阶段以 `appdoc_binding` 失败（`VERIFICATION_FAILED`）。

### 4. 检查和打包

```bash
npx buckyos pikg doctor ./dapp_meta
npx buckyos pikg build ./dapp_meta
npx buckyos pikg pack ./dapp_dist
npx buckyos pikg info ./dapp_dist/hello-docker-0.1.0.pikg
```

`pikg build` 按镜像 ID 导出镜像，压缩成 `amd64_docker_image.tar.gz`，并把镜像名和摘要写进应用的元数据文档 `APPDOC.json`。`pikg info` 应当显示 `valid` 为 `true`，`app.app_type` 为 `dapp`。这个样例打出来约 3 MB；包的大小大致等于镜像压缩后的大小。

## 包配置要点

`app.json` 顶层的字段是固定的，写了不认识的字段，`pikg build` 会报 `SCHEMA_VALIDATION_FAILED`。但 `service_config_tips` 里面不认识的键不会报错，会被直接忽略，例如写成 `env`、`ports` 不会有任何效果。写完之后，对照本文和 `APPDOC.json` 检查一遍。

`service_config_tips` 里与移植有关的键：

| 键 | 作用 |
| --- | --- |
| `service_endpoints` | 服务入口：协议、容器里的端口、对外暴露方式 |
| `local_cache_mount_points` | 需要可写、但丢了也无所谓的缓存目录 |
| `data_mount_points`、`external_mount_points` | 要挂进容器的 Zone 文件夹，安装时由用户选择 |
| `buckets`、`storage_quota_mib` | 应用对象桶（应用保存对象的命名空间）与空间上限 |
| `container_param` | 追加给容器运行时的参数 |

`permissions` 声明应用要访问的、不属于它自己的资源，例如用户的主目录。只用自己的数据目录时不用声明。

## 端口与入口

`service_endpoints.www.inner_port` 是程序在容器里监听的端口。程序必须监听 `0.0.0.0`，不能只监听 `127.0.0.1`，否则端口映射到不了它。用户从桌面打开应用时，桌面会等这个端口应答 HTTP 请求再进入应用，最多等 30 秒，所以程序启动时的初始化放在监听之前即可。

节点上的端口由调度器分配，不用你管：`www` 入口的节点端口是 `10000 + 16 × 应用序号`（序号在安装时分配，完整规则见[路径与端口](enterprise/paths-and-ports.md)），node-daemon 用 `-p <节点端口>:<inner_port>` 启动容器，网关再把 `<主机名>.<Zone 域名>` 的请求转到节点端口。主机名的分配规则和静态网页应用相同：默认是应用名，Zone 所有者以外的用户是 `<应用名>-<用户>`，以 `app status` 输出的 `web_hosts` 为准，见[静态网页应用](app-static-web.md)。

只有名为 `www` 的入口会得到域名。其他名字的入口，节点端口直接等于 `inner_port`，可能和别的程序冲突，也没有域名。所以一个应用最好只有一个 HTTP 入口，命名为 `www`。

网关在每个应用域名下都接管了一批系统路径：`/kapi/`、`/sso_callback`、`/sso_refresh`、`/sso_logout`、`/sso/oauth/`、`/sso/did_start`、`/sso/did_callback`、`/1.0/identifiers/`、`/.well-known/`、`/ndm/`、`/ndn/`、`/s3/`、`/bucket/`、`/nfs/v1/`、`/home/`。这些请求不会到达容器。程序自己的页面和接口如果用到这些路径，需要改。网关会给转发的请求加上 `X-Forwarded-Proto` 和 `X-Forwarded-Host`，程序生成绝对地址时应当读取它们。

> **规划：** `expose.route` 还接受 `{"type": "port", "preferred_port": ...}`，意思是直接对外开放一个端口，用于非 HTTP 的协议。这个声明能通过校验，但调度器和网关目前没有处理它。

## 数据目录与持久化

容器启动时，node-daemon 挂载这几个目录：

| 容器里的路径 | 节点上的路径 | 权限 | 说明 |
| --- | --- | --- | --- |
| `$BUCKYOS_DATA_DIR` | `$BUCKYOS_ROOT/data/home/<用户>/.local/share/<AppId>` | 读写 | 应用的持久数据，重启、升级都保留 |
| `/tmp` | `/tmp/buckyos/<用户>/<AppId>` | 读写 | 临时文件 |
| `/opt/buckyos/etc` | `$BUCKYOS_ROOT/etc` | 只读 | 系统配置 |
| `local_cache_mount_points` 声明的路径 | `/tmp/buckyos/<用户>/<AppId>/` 下 | 读写 | 缓存 |

`$BUCKYOS_DATA_DIR` 在容器里的值形如 `/opt/buckyos/data/home/devtest/.local/share/hello-docker.devtest.bns.did`，随安装用户不同而不同，所以程序要从环境变量读取，不能写死。很多程序把数据目录写死成 `/data` 之类的路径，或者用命令行参数指定。这种情况在镜像里加一个启动脚本做转接：

```sh
#!/bin/sh
set -eu
mkdir -p "$BUCKYOS_DATA_DIR"
exec /usr/local/bin/myserver --data-dir "$BUCKYOS_DATA_DIR" --listen 0.0.0.0:8080
```

上表里读写挂载的目录本身被设成所有人可写，镜像里用非 root 用户运行程序也能写入。

节点开启了 SELinux 时（例如 Fedora、RHEL 默认的 Enforcing 模式），容器只能写入标签为 `container_file_t` 的文件。上表里读写的宿主目录由 Docker 在每次启动容器时打上这个标签（挂载选项 `z`，几个容器可以共用同一个目录），从备份恢复或从别处移进来的文件也会在下次启动时改过来。只读的挂载不改标签。

缓存目录这样声明，值为 `null` 表示没有额外说明：

```json
"local_cache_mount_points": { "/var/cache/myserver": null }
```

卸载时，`app uninstall --data retain` 保留应用数据，`--data delete` 删除 `$BUCKYOS_DATA_DIR` 对应的目录和临时目录。

### 挂载 Zone 里已有的文件夹

`data_mount_points` 和 `external_mount_points` 用来把 Zone 里已有的文件夹（例如用户的照片库）挂进容器。两个字段的处理方式相同，区别只在桌面安装界面给的默认权限：声明里没有写 `access` 时，前者读写，后者只读。`app.json` 里只声明容器里的路径。它是 Linux 路径，以 `/` 开头，不能带 `.`、`..`、`\` 和 `:`；节点是 Windows 或 macOS 时也这样写：

```json
"data_mount_points": { "/mnt/photos": null }
```

声明了不等于会挂载。要不要挂、挂哪个文件夹，在安装时决定；不指定就不挂。在桌面上安装时，安装界面为每个声明的路径给一个开关，打开时让用户选一个 Zone 文件夹。用 CLI 安装时，把选择写进一个 JSON 文件：

```json
{
  "install_params": {
    "data_mount_points": {
      "/mnt/photos": { "target_path": "cyfs:///home/devtest/photos", "access": "read_only" }
    }
  }
}
```

再用全局参数 `--input` 把它交给 `app fetch`，生成的安装计划里就带上这个挂载：

```bash
npx buckyos --profile dv --session-token-file ./.dv-session-token --non-interactive --input ./install-input.json \
  app fetch ./dapp_dist/hello-docker-0.1.0.pikg --plan ./hello-docker.install-plan.json
```

- 安装参数里的容器路径必须是 `app.json` 声明过的，否则计划的 `config` 为 `NOT_READY`，提示 `unknown mount point`。
- `target_path` 是 Zone 文件夹的地址，写成 `cyfs:///<路径>`，`<路径>` 是它在 Zone 文件系统里的路径：devtest 个人目录下的 `photos` 文件夹是 `/home/devtest/photos`。它不是节点上的磁盘路径，所以在哪种操作系统的节点上都一样；也因此只能指向本 Zone 的文件，不能指向 `$BUCKYOS_ROOT/etc` 这类系统目录或别的 Zone。写法不对时，计划的 `config` 为 `NOT_READY`。
- 文件夹不存在时，容器启动时会创建它；读写挂载时，新建的文件夹被设成所有人可写。已有的文件夹不会被改动权限，镜像里用非 root 用户运行的程序要写入它，得它本来就允许。
- 文件夹位于“文件”里挂载进来的磁盘或网络共享上时，容器挂到的就是那个磁盘或共享；它离线时容器起不来，错误信息会指出这个文件夹当前不可用。
- 节点开启了 SELinux 时，读写挂载的文件夹和上表里的目录一样会被打上 `container_file_t` 标签，只读的不改。文件夹实际不在 `$BUCKYOS_ROOT/data` 下时（例如在“文件”里挂载进来的磁盘上），它的标签归用户管理，不会被改；这时容器能不能写入取决于它原来的标签，不是 `container_file_t` 时，node-daemon 启动容器时会在日志里给出一条警告，指出这个挂载。
- `access` 必须写，取 `read_only` 或 `read_write`。
- 升级沿用上一次的安装参数，挂载保持不变。卸载时，无论 `--data` 选哪种，这些文件夹都不会被删除。

## 环境变量

容器会收到一组身份变量，完整的说明见 [BuckyOS Runtime](runtime.md)。移植时常用的是：

| 变量 | 用途 |
| --- | --- |
| `BUCKYOS_DATA_DIR` | 持久数据目录 |
| `BUCKYOS_APP_INSTANCE_ID` | 本实例的标识，`<AppId>@<用户>` |
| `BUCKYOS_OWNER_USER_ID` | 安装这个实例的用户 |
| `BUCKYOS_HOST_GATEWAY` | 从容器访问宿主网关的主机名（Docker 下是 `host.docker.internal`） |
| `BUCKYOS_APP_TOKEN` | 用来换会话令牌的登录断言，调用系统服务时由 SDK 使用 |

程序自己需要的环境变量（数据库地址、功能开关等），写进镜像的 `ENV`，或者在启动脚本里设置。`container_param` 也能传 `-e KEY=VALUE`，它会被拆成参数，原样追加在容器运行时的参数后面、镜像名前面。但安装确认页会把 `container_param` 单独列为风险项，而且 Windows WSL containers 不一定支持 Docker 专有的参数，能放在镜像里的就不要用它。

> **规划：** `service_config_tips.bash_envs` 和 `start_param` 能写进包里，但 node-daemon 目前不会把它们交给容器，不要依赖。

基于 Alpine（musl）的镜像在 Windows WSL containers 里解析不了宿主地址 `host.wslc.internal`。要调用系统服务、又要支持 Windows 的应用，用基于 glibc 的基础镜像。

## Zone 统一登录

最省事的做法不用改代码：把 `www` 入口的 `allow_guest` 设为 `false`。这样只有登录了 Zone、而且在这个应用“访问范围”内的用户才能打开它，没有登录的请求被网关重定向到 `https://sys.<Zone 域名>/login`，登录后回到原页面。`allow_guest` 只决定第一次安装时的访问范围：`false` 时只有所有者本人能用，`true` 时还放行未登录的访客。之后所有者可以在桌面里这个应用的“访问范围”中改成“只有我”“指定的人或组”或“所有人含访客”，升级不会覆盖。访问范围怎么判断，见[静态网页应用](app-static-web.md)的“谁能打开”。

程序原有的账号系统仍然在，用户可能要再登录一次。对个人使用的实例，常见的做法是只建一个管理员账号，或者关掉程序自己的登录。

想直接使用 Zone 的用户身份，要改一点代码。网关检查过的会话 Cookie `buckyos_session_token` 会随请求到达容器，它是 verify-hub（统一登录、签发会话令牌的服务）签发的 JWT，`sub` 字段是用户 ID。刷新令牌的 Cookie `buckyos_refresh_token` 也会一起转发进来，程序不要记录或转发这两个 Cookie。网关不会另加表示用户身份的请求头。

在 Linux 上，容器端口映射在节点的所有网卡上（`0.0.0.0`），局域网里的机器可以绕过网关直接访问这个端口，伪造一个 Cookie。所以后端不能只解析 Cookie，要请 verify-hub 校验。先按 [BuckyOS Runtime](runtime.md) 的“TypeScript：应用服务”初始化 Runtime，然后：

```ts
import { buckyos, parseSessionTokenClaims } from 'buckyos/node'

async function currentUser(sessionToken: string): Promise<string | null> {
  try {
    await buckyos.getVerifyHubClient().verifyToken({
      session_token: sessionToken,
      expected_target: { kind: 'app', app_instance_id: process.env.BUCKYOS_APP_INSTANCE_ID! },
    })
  } catch {
    return null // 签名无效、已过期，或者不是签给本实例的令牌
  }
  return parseSessionTokenClaims(sessionToken)?.sub ?? null
}
```

`verifyToken()` 校验通过时返回 `true`，不通过时抛出异常，不会返回 `false`。`expected_target` 保证令牌是签给这个应用实例的：同一个用户在别的应用、控制面板里的令牌都会被拒绝。

## 安装、升级与卸载

安装、访问、升级、回滚和卸载的命令与静态网页应用相同，见[静态网页应用](app-static-web.md)。第一次安装同样是先 `app fetch` 生成计划（要挂载目录时带上 `--input`），再 `app install --plan`：

```bash
npx buckyos --profile dv --session-token-file ./.dv-session-token --non-interactive --yes --timeout 10m \
  app install ./dapp_dist/hello-docker-0.1.0.pikg --plan ./hello-docker.install-plan.json
```

和静态网页应用不同的几点：

- 安装要把镜像载入节点并启动容器，比静态网页应用慢，CLI 要加 `--timeout 10m`。容器名是 `buckyos-app-<主机名>`。
- 未签名的容器应用按“高风险”评估，安装确认页会列出“会在你的设备上运行它自己的程序”等风险项；用了 `container_param` 时还会多一项“容器参数”。
- 升级时，`app.json` 的 `version`、镜像标签、`pikg.json` 里的 `source.image` 和 `pikg_file` 要一起改：

```bash
docker build -t local/hello-docker:0.1.1-amd64 ./image
# 修改 app.json 的 version，pikg.json 的 source.image 与 pikg_file
npx buckyos pikg build ./dapp_meta
npx buckyos pikg pack ./dapp_dist
npx buckyos --profile dv --session-token-file ./.dv-session-token --non-interactive --yes --timeout 10m \
  app install ./dapp_dist/hello-docker-0.1.1.pikg
```

升级会用新镜像重建容器，`$BUCKYOS_DATA_DIR` 里的数据和安装参数保留，期间应用会短暂不可用。新版本如果要迁移数据格式，在程序启动时自己完成；`app rollback` 换回上一版的镜像重建容器，只回退程序，不回退数据。卸载时，节点会删掉当前版本的镜像。

排查问题时，在节点上用 `docker logs buckyos-app-<主机名>` 查看容器输出；系统服务的日志在 `$BUCKYOS_ROOT/logs` 下。

## 对应实现

- `../buckyos-websdk/cli/modules/pikg.ts`：`pikg init --kind docker`，镜像检查与导出
- `../buckyos-websdk/src/pikg/appdoc.ts`：`app.json`、`service_config_tips` 的校验，子包与架构的对应
- `src/kernel/buckyos-api/src/app_doc.rs`：AppDoc、`ServiceConfigTips`、挂载点声明
- `src/kernel/buckyos-api/src/app_install.rs`：安装参数 `InstallParams`
- `src/kernel/buckyos-api/src/app_mgr.rs`：运行配置 `ServiceSpecConfig`
- `src/kernel/buckyos-api/src/pikg_trust.rs`：安全等级、风险等级与风险项
- `src/frame/control_panel/src/app_install_deployer.rs`：由声明和安装参数合成运行配置
- `src/kernel/scheduler/src/scheduler.rs`：实例端口分配
- `src/kernel/scheduler/src/install_plan_executor.rs`：主机名与初始访问范围
- `src/kernel/scheduler/src/system_config_agent.rs`：应用域名的网关入口
- `src/kernel/buckyos-api/src/app_availability.rs`：访问范围的判断规则
- `src/frame/control_panel/src/app_install_driver.rs`：安装前的校验（`appdoc_binding` 等）
- `src/kernel/node_daemon/src/app_loader.rs`：镜像载入、`docker run` 参数、挂载与路径检查、环境变量、卸载清理
- `src/rootfs/etc/boot_gateway.yaml`：系统路径、登录检查、转发头
- `src/kernel/verify_hub/src/main.rs`：`verify_token`
- `../buckyos-websdk/src/verify-hub-client.ts`：`verifyToken()`
- `../buckyos-websdk/cli/core/app.ts`：全局参数 `--input` 的读取
- `test/app_installer_test/pikg_samples/docker/`：本文用到的样例

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [App 包的权限、端点与运行配置](../../design/sdk/app-package-config.md)
- [第三方应用开发：从 HTTP Server 到本地 DV 测试](../../design/sdk/app-dev-quickstart.md)
- [PIKG 类型登记表](../../design/pikg/types.md)
- [BuckyOS 里的 Path](../../design/path_usage.md)
- [环境变量协议](../../design/arch/11_env_contract.md)
