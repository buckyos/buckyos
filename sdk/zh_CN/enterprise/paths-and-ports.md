# 路径与端口

本文列出 BuckyOS 在服务器上使用的目录和端口：运行时目录下每个子目录放什么，哪些要备份、哪些可以清理，应用容器能看到宿主机的哪些目录；哪些端口要对外开放，哪些只应在本机访问。写给做部署、防火墙和备份规划的管理员。应用开发者看到的路径见 [移植已有应用](../app-port-existing.md)。

## 运行时目录

BuckyOS 的程序和数据都放在运行时目录里，文档中写作 `$BUCKYOS_ROOT`。Linux 上默认是 `/opt/buckyos/`。

程序按下面的顺序确定运行时目录：

1. 环境变量 `BUCKYOS_ROOT`。
2. 从程序自己所在的目录往上找，找到含有 `applist.json` 的目录（即 `bin/`），它的上一级就是运行时目录。
3. 都没有时用默认值。

`security/` 默认在运行时目录下，也可以用环境变量 `BUCKYOS_SECURITY_ROOT` 放到别处。

### 各子目录

| 目录 | 放什么 | 备份 |
| --- | --- | --- |
| `bin/` | 系统程序，每个服务一个子目录，如 `bin/node-daemon/`、`bin/node-updater/`；已安装应用的程序包（`bin/pkgs/`）；`bin/applist.json` | 只备份 `applist.json` |
| `libexec/` | `buckyos` 命令行工具和 Agent 工具的脚本与 SDK | 不备份 |
| `tools/` | 扩展工具：节点上所有 Agent 共用的 ffmpeg、pandoc、python3 等工具包，由系统安装 | 不备份 |
| `etc/` | 配置：节点身份、Zone 文档、网关配置、所在网络 | 备份，随程序安装的文件和本机相关的文件除外 |
| `security/` | 私钥和敏感配置 | 备份 |
| `local/` | 本机的服务数据，其中包括 system-config 的数据库 | 备份，缓存除外 |
| `data/` | 用户文件、应用数据、服务数据库、Zone 共享数据 | 备份，`data/cache/` 除外 |
| `storage/` | 内核的持久存储：NamedStore（按内容寻址保存对象和文件块） | 备份 |
| `logs/` | 各服务的日志 | 不备份 |
| `tmp/` | 临时文件 | 不备份 |
| `share/`、`licenses/` | 许可证文本 | 不备份 |

“备份”一列指 `node_updater export` 的范围，见 [关键数据与备份恢复](backup-and-key-data.md)。

### 需要认识的文件

`etc/`：

- `node_identity.json`：本节点属于哪个 Zone、哪个所有者，节点的 DID。有这个文件就表示节点已经激活。
- `zone_document.jwt`：所有者签名的 Zone 文档。`<Zone 主机名>.zone_lkgs.json` 是上一次被接受的 Zone 文档；`<Zone 主机名>.zone.json` 是本地覆盖文件，命令行离线激活的节点用它。启动时怎样使用它们见 [内核流程：启动引导](../../../doc/zh_CN/flow-boot.md)。
- `machine.json`：节点接入的网络（`buckyos.ai` 或 `buckyos.io`）。`product.json`：版本类型，`full` 运行容器，`lite` 不运行；没有这个文件时按 `full` 处理。这两个文件属于这次安装和这台机器，不属于 Zone，所以不进备份。
- `boot_gateway.yaml`、`cyfs_gateway.yaml`、`node_gateway*.json`、`user_gateway.yaml`、`post_gateway.yaml`：网关配置。
- `scheduler/`：调度器的公开启动模板。
- `host_account.json`：开启了宿主机访问的 Agent 在本机使用的 Linux 账号。

`security/`：

- `start_config.json`：激活时写入的启动配置，含所有者文档、Zone 名、管理员密码的摘要和域名托管方式。首次启动时用它初始化 system-config。
- `<设备名>.<Zone 主机名>/`（例如 `ood1.home.example.com/`）：本节点的设备私钥。
- `dns_credentials/<id>.json`：DNS 服务商的 token，只有 DNS 选“DNS API”时才有。文件权限 0600，目录 0700。
- `<域名>/`、`_.<域名>/`：Zone 域名证书的私钥 `server.private.pem`。证书的公开部分 `server.fullchain.pem` 和 `server.meta.json` 在 `local/identity/` 下的同名目录。
- `scheduler/`：调度器的私有启动模板。

`local/`：

- `system_config/`：system-config 的数据库。system-config 是 Zone 的键值存储，用户、设备、服务与应用的配置、权限都在这里，是 Zone 配置的唯一来源。
- `identity/`：设备的 DID 文档，以及 Zone 域名证书的公开部分。
- `kmsg/`、`node_daemon/`、`task-manager/` 等：各服务在本机的状态。`did_docs/` 是 DID 文档的缓存。

`data/`：

- `home/<用户>/`：用户的文件。其中 `.local/share/<应用 ID>/` 是应用的数据，`agents/<Agent ID>/` 是 Agent 的工作目录（AgentRoot）。
- `srv/library/`：Zone 内共享的资料库。`srv/publish/`：Zone 对外公开的内容。`srv/<服务>/`：服务的持久数据。
- `<服务>/`、`<用户>/<应用>/`：系统服务和应用的关系数据库（SQLite）。`.fsdb/`：文件服务（nfs-server）的数据库，记录文件权限、分享等信息。
- `var/<服务>/`：服务的运行数据，例如登录会话、网关状态。
- `cache/`：各服务可以重建的缓存，在 `cache/<服务>/` 下，本地模型的权重也在这里（`cache/local-models/weights/`）。直接放在 `cache/` 下的 `*.pikg` 是随系统安装的内置应用包。

`storage/`：`named_store.json` 列出 NamedStore 的各个存储位置，默认是同目录下的 `named_store1`、`named_store2` 等子目录，也可以指到运行时目录以外；`apps/<实例键>/` 是各应用实例（脚本应用、Agent）自己的存储。

运行时目录以外，BuckyOS 还使用：

- `/etc/systemd/system/buckyos.service`：系统服务单元。
- `/tmp/buckyos/`：应用和服务的临时文件。
- Docker 的命名卷：每个应用实例一个 `buckyos-instance-<实例键>`，以及所有 Agent 共用的扩展工具卷 `buckyos-tools`（Linux 上它的内容就是运行时目录下的 `tools/`）。
- Docker 镜像 `paios/aios`（应用和 Agent 的运行环境）和 `paios/exttool`（扩展工具的初始内容）。

### 哪些可以清理，哪些不能动

可以清理：

- `logs/`：旧的日志文件。
- `tmp/` 和 `/tmp/buckyos/`：临时文件。
- `data/cache/<服务>/`：可以重建的缓存。空间紧张时，在停止服务后清理，代价是重新下载或重新计算；本地模型的权重删掉后要重新下载。`data/cache/` 下的 `*.pikg` 不要删。

不要手工改动或删除：`etc/`、`security/`、`local/`、`storage/`，以及 `data/` 里 `cache/` 以外的部分。`local/` 虽然叫“本机数据”，但 system-config 的数据库就在里面，删掉等于丢掉整个 Zone 的配置。

卸载时怎样处理这些目录，见 [企业部署指南](deploy.md) 的“卸载”一节。

### 应用容器能看到什么

应用和 Agent 运行在 Docker 容器里，只能看到挂载进去的目录：

| 容器内路径 | 宿主机上的位置 | 权限 |
| --- | --- | --- |
| `/mnt/buckyos/pkg` | 应用的程序包 | 只读 |
| `/opt/buckyos/instance` | 这个应用实例的 Docker 命名卷，放程序包工作副本、依赖缓存 | 读写 |
| `/opt/buckyos/data/home/<用户>/.local/share/<应用 ID>`，Agent 是 `/opt/buckyos/data/home/<用户>/agents/<应用 ID>` | 运行时目录下的同名路径，即 `data/home/<用户>/…` | 读写 |
| `/opt/buckyos/logs` | `logs/apps/<实例键>/` | 读写 |
| `/opt/buckyos/storage` | `storage/apps/<实例键>/` | 读写 |
| `/opt/buckyos/tools` | 扩展工具卷 `buckyos-tools` | 只读 |
| `/opt/buckyos/etc` | `etc/` | 只读 |

`<实例键>` 是每个应用实例一个的哈希值。Agent 容器另外只读挂载 `buckyos` 命令行工具（`/opt/buckyos/libexec/buckyos-tool`）；开启了主目录访问的 Agent 还能看到所有者的整个 `data/home/<用户>/`。应用还可以在包里声明额外的挂载，宿主机一侧限制在运行时目录以内。

服务器开启了 SELinux 时，容器只能写入标签为 `container_file_t` 的文件。表里读写的目录，以及应用挂载的、实际位于 `data/` 下的读写文件夹，由 Docker 在每次启动容器时打上这个标签（挂载选项 `z`），恢复备份后也会在下次启动时改过来；只读的挂载不改。实际位于 `data/` 以外的文件夹（例如“文件”里挂载进来的磁盘）不改标签，容器写不进去时 node-daemon 的日志里有一条警告指出这个挂载，要让容器写入，管理员自己给它打标签。

`security/` 永远不挂载进容器。如果 `etc/` 里出现了 `start_config.json`、`ca_key.pem`，或者 `etc/scheduler/boot.template.toml` 里含有私钥，node-daemon 会拒绝创建容器，提示先把它们移到 `security/`。

## 端口

### 需要对公网开放的端口

只有下面三个端口可能需要从公网访问，具体开哪些取决于激活时选的接入方式（见 [企业部署指南](deploy.md)）：

| 端口 | 协议 | 用途 |
| --- | --- | --- |
| 80 | TCP | ZoneGateway（Zone 的对外入口）的 HTTP 入口 |
| 443 | TCP | ZoneGateway 的 HTTPS 入口。有 SN 账号或启用了自有域名托管时由调度器配置。命令行离线激活的 Zone 可在 `etc/post_gateway.yaml` 配置 TLS 监听器和证书 |
| 2980 | TCP | rtcp 隧道的默认端口，激活时可以改。rtcp 是基于设备 DID 认证的隧道协议，Zone 里的设备和客户端靠它直连 |

ZoneGateway 由 cyfs-gateway 提供，负责公网访问、TLS 终止和按子域名把请求转给各个服务，见 [内核：cyfs-gateway](../../../doc/zh_CN/kernel-gateway.md)。

### 只在本机或局域网访问的端口

下面这些端口不要对公网开放。其中大多数监听在所有地址上（只监听 `127.0.0.1` 的已经注明），要靠防火墙挡住外部访问。

| 端口 | 服务 | 说明 |
| --- | --- | --- |
| 3180 | NodeGateway | 本节点的统一入口，也就是本机的 cyfs-gateway |
| 3181 | node-daemon | kevent（内核事件通知）的 HTTP 入口 `/kapi/kevent` |
| 3182 | 激活页 | 只在节点未激活时监听；激活后关闭 |
| 3183 | node-daemon | kevent 的原生 TCP 入口，给容器里的应用用 |
| 3184 | Node Executor | 在节点上执行命令的入口，只监听 `127.0.0.1`，在节点设置里启用时才有；远端设备经 rtcp 进入 |
| 3185 | NodeGateway | Node Executor 的 SOCKS5 入口。按来源地址只接受 `127.*` 和 `172.*`（Docker 网桥所在的网段） |
| 3186 | NodeGateway | 跨 Zone 访问的 SOCKS5 出口，只监听 `127.0.0.1` |
| 3200 | system-config | |
| 3300 | verify-hub | 统一登录和签发会话令牌 |
| 3380 | task-manager | |
| 3400 | scheduler | 调度器 |
| 13451 | NodeGateway | 网关的控制接口，只监听 `127.0.0.1`，只接受用网关本地私钥签发的令牌；node-daemon 用它查询隧道状态 |

kevent 的两个入口不检查调用方身份，是 3181、3183 必须挡在防火墙后面的原因之一。

其余系统服务使用 4000–4999：

| 端口 | 服务 | 端口 | 服务 |
| --- | --- | --- | --- |
| 4000 | repo-service | 4070 | workflow |
| 4020 | control-panel | 4110 | nfs-server（只监听 `127.0.0.1`） |
| 4030 | kmsg | 4120 | aiworkspace（只监听 `127.0.0.1`） |
| 4040 | aicc | 4130 | homestation |
| 4050 | msg-center | 4140 | local-models（只监听 `127.0.0.1`） |

系统服务的端口由调度器固定分配。各服务是做什么的，见 [系统默认服务](../../../doc/zh_CN/system-services.md)。

还有一个 UDP 端口：AiWorkspace 会话语音的媒体端口 4122，监听本机的出口地址和 `127.0.0.1`。浏览器直接连这个地址，不经中转，所以参与语音的浏览器要能直接到达它。在 aiworkspace 的环境变量里设 `AIWS_MEDIA_PORT` 可以改端口，设为 `off` 关闭语音。

> **规划（部分实现）：** 多 OOD 的 Zone 里，OOD 之间在局域网上用 UDP 2980 互相发现（与 rtcp 的 TCP 2980 端口号相同，协议不同），并经 rtcp 访问彼此的 3200 等端口。这部分代码已有，但多 OOD 的 Zone 还不能完整运行，单 OOD 的节点不监听 UDP 2980。

### 应用的端口

应用的端口从 10000 开始，每个应用一段 16 个端口：主服务（`www`）用 `10000 + 序号 × 16`，其中 10080 是浏览器禁止访问的端口，落到它时改用 10081。本地模型的推理引擎用同一段里的 `10000 + 序号 × 16 + 8`，只监听 `127.0.0.1`。序号在应用安装时分配，之后不变，所以端口也不变。应用主服务的端口由 Docker 映射到宿主机的所有地址上，同样要靠防火墙挡住。客户端应该读服务发现的结果，不要按公式自己算。

在用户电脑上，BuckyOS App 可能监听 `127.0.0.1:3187`，给系统浏览器提供代理配置。它与服务器无关。

## 对应实现

- `../buckyos-base/src/buckyos-kit/src/path.rs`：运行时目录的确定顺序和各服务目录的辅助函数
- `src/bucky_project.yaml`：安装的模块（程序文件）和数据路径
- `src/rootfs/`：运行时目录的模板，`src/rootfs/etc/boot_gateway.yaml` 定义 80、3180、3185、3186 和 rtcp 端口
- `src/kernel/node_updater/src/backup/scope.rs`：备份包含和排除的路径
- `src/kernel/node_daemon/src/app_loader.rs`：容器挂载、`etc/` 敏感文件检查
- `src/kernel/node_daemon/src/paios_images.rs`：`paios` 镜像和扩展工具卷 `buckyos-tools`
- `src/kernel/buckyos-api/src/product.rs`：`etc/product.json` 与版本类型
- `src/kernel/node_daemon/src/kevent_server.rs`：kevent 的 3181、3183 端口
- `src/kernel/node_daemon/src/finder.rs`：多 OOD 时的局域网发现（UDP 2980）
- `src/kernel/node_daemon/src/active_server.rs`：激活页端口 3182
- `src/kernel/scheduler/src/system_config_builder.rs`：系统服务的端口分配
- `src/kernel/scheduler/src/system_config_agent.rs`：ZoneGateway 443 端口（`zone_tls`）
- `src/kernel/scheduler/src/scheduler.rs`：应用端口的分配规则
- `src/kernel/buckyos-api/src/`：各服务的端口常量（`*_SERVICE_PORT`、`BASE_APP_PORT`），`local_models.rs` 是本地模型引擎端口
- `src/frame/aiworkspace/server/src/media.rs`：会话语音的 UDP 端口
- `../buckyos-base/src/buckyos-kit/src/log_util.rs`：日志目录与 `logs/log_settings.cfg`

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [BuckyOS 里的 Path](../../../design/path_usage.md)
- [系统里的关键数据](<../../../design/key data.md>)
