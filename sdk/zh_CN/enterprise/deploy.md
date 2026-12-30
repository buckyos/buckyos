# 企业部署指南

本文写给在 Linux 服务器上部署 BuckyOS 的系统集成商和管理员：服务器要满足什么条件，怎样从源码构建并安装、激活、升级和卸载，出了问题从哪里查起。读完可以把一台服务器装成一个能登录使用的 Zone。各发行版的区别见 [BuckyOS 企业版](README.md)。

## 整体过程

一台装好 BuckyOS 的服务器上只有一个系统服务 `buckyos.service`，它运行 `node_daemon`。node-daemon 是每个节点上的收敛进程：读取本节点应有的配置，把各个系统服务和应用拉到目标状态。程序和数据都在运行时目录 `/opt/buckyos/` 下，各子目录的用途见 [路径与端口](paths-and-ports.md)。

部署分三步：

1. 安装。程序文件放进 `/opt/buckyos/`，注册并启动 `buckyos.service`。
2. 激活。节点还没有所有者时，node-daemon 在 3182 端口提供激活页。激活就是为这个节点绑定所有者、身份和域名，节点因此成为一个新 Zone 的 OOD（承载核心服务的节点）。激活后 3182 端口关闭。
3. 登录使用。首次启动完成、DNS 和 HTTPS 就绪后，打开 `https://sys.<Zone 域名>/login`，用所有者的用户名和激活时设置的密码登录。Zone 根域名可以另作官网。

现在一台服务器激活后就是一个只有一个 OOD 的 Zone。

## 服务器要求

- 操作系统：带 systemd 的 Linux。
- CPU 架构：x86_64（`amd64`）或 ARM64（`aarch64`）。
- 权限：安装和运行都需要 root，`node_daemon` 以 root 身份运行。
- 容器：应用和 Agent 运行在 Docker 容器里，服务器上要装好 Docker 并启用 `docker.service`。
- 磁盘：除了数据，还要给程序文件、扩展工具（`tools/`，节点上所有 Agent 共用的 ffmpeg、pandoc、python3 等）和容器镜像留出空间。
- 时间：系统时间要准。证书检查按节点的时间判断是否在有效期内。

### 网络与接入方式

激活页的第一步是“选择设备的接入方式”，决定外部怎样访问这台服务器：

| 接入方式 | 适合 | 需要从公网开放的端口 |
| --- | --- | --- |
| SN 中转 | 没有公网地址的内网服务器 | 不需要，流量加密后经 SN 转发 |
| 直连 | 可通过公网 IPv4 访问服务器的映射端口，IPv4 地址可以变化 | 同时开放 443 和 2980 时，浏览器和 RTCP 客户端均可直连。只开放 RTCP 端口（默认 2980）时，浏览器经 SN 中转 |
| 固定公网 IP | 云服务器、VPS | 80、443、2980 |

SN（Super Node）是公网上的协助节点，为 Zone 提供 DDNS、证书挑战和中继。2980 是 rtcp 的默认端口；rtcp 是 BuckyOS 基于设备 DID 认证的隧道协议，Zone 里的设备和客户端靠它直连。

按部署方式放行出站流量。离线激活在本机完成；拉取容器镜像、使用 SN 和在线签发证书分别需要访问对应的服务。通过 DNS API 签发证书时，网关还要能访问 DNS 服务商的 API 和权威 DNS 的 53 端口。公网入站只开放所选方式需要的 BuckyOS 端口，SSH 等管理入口按现有策略保留。完整清单见 [路径与端口](paths-and-ports.md)。

## 安装

公开仓库提供的安装方式是从源码构建：在一台构建机上构建，再通过 SSH 装到服务器上。这样集成商也可以先审查源码，再用自己认可的工具链构建。

### 1. 构建

构建机用一台与服务器同架构的 Linux，因为构建结果里带有构建机上的 Deno。把 `buckyos`、`cyfs-gateway`、`buckyos-websdk` 三个仓库检出到同一个父目录，让构建使用本地 SDK 和 CLI 源码。以下构建机命令使用 Bash，从这个父目录执行。工具链依赖见[搭建开发环境](../dev-environment.md)。

```bash
(cd buckyos && python3 devenv.py --skip-buckyos-dir)
```

`devenv.py` 把 uv 和 Deno 装在当前用户的主目录下，运行它的那个终端还找不到它们。新开一个终端，回到这个父目录再构建：

```bash
ARCH=amd64
(cd cyfs-gateway/src && uv run buckyos-build --app=cyfs-gateway "$ARCH") &&
  (cd buckyos/src && uv run buckyos-build.py "$ARCH")
```

ARM64 把 `amd64` 换成 `aarch64`。构建结果在两个仓库的 `src/rootfs/` 下。

### 2. 复制到服务器

沿用上一步的构建机目录，把示例 SSH 地址换成自己的服务器。`deploy` 账号需要免密 sudo。使用 SSH 直接登录 root 时，将数组中的 `--remote deploy@server.example.com --sudo` 换成 `--remote root@server.example.com`。先装 `buckyos`，再装 `cyfs-gateway`。

```bash
deploy_args=(--remote deploy@server.example.com --sudo --target-rootfs /opt/buckyos)
(cd buckyos/src && uv run buckyos-install --app=buckyos "${deploy_args[@]}") &&
  (cd cyfs-gateway/src && uv run buckyos-install --app=cyfs-gateway "${deploy_args[@]}")
```

目标目录不存在或为空时，`buckyos-install` 走全新安装：复制程序文件，并初始化数据目录；目录里已有安装时，只覆盖程序文件。它不注册系统服务、不启动、不激活，也不检查应用兼容性、不迁移数据。不要加 `--all` 或 `reinstall`：它们会清理并重新初始化，删掉身份、配置和运行数据。

### 3. 网络配置

在同一构建机终端生成 `release` 网络、`full` 版本的配置。

```bash
config_dir=$(mktemp -d)
(cd buckyos/src && deno run -A make_config.ts release --edition full --rootfs "$config_dir")
```

把 `$config_dir` 下的 `etc/machine.json`、`etc/product.json` 和 `bin/node-active/active_config.json` 复制到服务器 `/opt/buckyos/` 下的同名位置。`release` 指 `buckyos.ai` 网络，`nightly` 指 `buckyos.io` 网络。二进制的发布通道单独记录，因此接入 `release` 网络的本地构建也可能在 `system info` 中显示 `nightly`。备份恢复时保留原节点的网络配置。

### 4. 容器镜像

先查看服务器的 `/opt/buckyos/bin/paios-images/`。其中若有 `paios_images.json`，node-daemon 会按清单从同目录的镜像包加载指定版本。源码安装及默认的本地系统包通常没有清单，需要自行准备与服务器架构对应的镜像。服务器可以从仓库拉取，也可以在联网机器上用 `docker save` 导出相同标签，在服务器上用 `docker load` 导入。以 amd64 为例，ARM64 将标签后缀改为 `aarch64`。

```bash
sudo docker pull paios/aios:latest-amd64
sudo docker pull paios/exttool:latest-amd64
```

`paios/aios` 提供 Agent 和 Script Host 应用的运行环境。`paios/exttool` 用于初始化共享工具卷；缺少它时工具卷可以启动，依赖预置工具的功能需要另行补齐。

### 5. 系统服务

在服务器上创建 `/etc/systemd/system/buckyos.service`：

```ini
[Unit]
Description=buckyos node daemon
After=network.target

[Service]
ExecStart=/opt/buckyos/bin/node-daemon/node_daemon --enable_active
User=root
WorkingDirectory=/opt/buckyos/bin
Restart=always

[Install]
WantedBy=multi-user.target
```

`Restart=always` 不能改成 `on-failure`：激活完成后 node-daemon 会正常退出，靠 systemd 重新拉起进入运行状态。然后：

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now buckyos.service
```

### 打成系统包

要分发系统包，在 `buckyos` 仓库根目录运行以下命令。默认生成 `publish/buckyos-linux-amd64-<版本>.deb`，加 `--format rpm` 可生成 RPM。要随包提供离线镜像，先在构建机准备第 4 步的两个镜像，再加 `--paios-images local`。

```bash
git submodule update --init src/publish &&
  uv run python make_local_pkg.py build-pkg --edition full
```

该命令默认生成 `release` 配置，并将 `etc/product.json` 和激活页的 `bin/node-active/active_config.json` 打入包。全新安装时仍需按第 3 步放好 `etc/machine.json`。若新节点选用 `nightly` 网络，同时采用该网络生成的 `active_config.json`。保留系统包自带的产品版本配置。安装脚本会创建和启动 `buckyos.service`，放好网络配置后重启服务再激活。升级时安装脚本检查应用兼容性并迁移数据。

卸载时，`.deb` 没有卸载脚本，`apt remove` 只删除包里的文件，`buckyos.service` 仍然启用着。`.rpm` 卸载时会停用服务，单元文件留在原处。两种包都要按“卸载”一节手工清理。

### 使用官方安装器

BuckyOS 正式发行的 Linux 版本附带安装脚本 `linux.sh`。拿到它时，以 root 运行即可完成上面全部步骤：它用 `apt` 或 `yum` 安装依赖和 Docker，下载并校验安装包，复制文件，写入同样的 `buckyos.service` 并启动，成功时提示打开 `http://127.0.0.1:3182/index.html`。常用参数：

| 参数 | 作用 |
| --- | --- |
| `--tag latest\|stable\|nightly` | 选版本通道，默认 `latest` |
| `--version <版本>` | 安装指定版本 |
| `--cluster release\|nightly` | 节点接入哪个网络，新安装默认 `release`；已有身份的节点不能换网络 |
| `--silent` | 不交互：升级前发现有应用在新版本上无法加载时，直接中止升级 |
| `--auto-update` | 只在已经安装、且有更新的版本时才升级，否则什么也不做 |

## 激活

### 打开激活页

激活页监听 `0.0.0.0:3182`，不需要登录，先打开它的人就能把节点激活到自己名下。所以 3182 端口不要对公网开放。

- 服务器在局域网里：在同一网络的电脑上打开 `http://<服务器地址>:3182/`。
- 云服务器：在自己的电脑上建 SSH 隧道，保持这个终端不关，再打开 `http://127.0.0.1:3182/`：

  ```bash
  ssh -N -L 3182:127.0.0.1:3182 <用户>@<服务器>
  ```

### 激活页的四步

1. 选择设备的接入方式：按上面的表选。选“固定公网 IP”时要填公网 IPv4，IPv6 可选。
2. 注册 SN(BNS) 账号时，填写用户名、电子邮箱、邀请码和管理密码，生成并按顺序备份 12 个单词的助记词。助记词是恢复所有者身份的唯一方式。已经注册过的，点“我已经注册过”，输入用户名、密码和助记词。
   - 用户名就是所有者在 BNS（BuckyOS 的去中心名字系统）上的名字。用户名只能使用小写英文字母、数字和连字符 `-`，必须以字母开头，不能以连字符结尾。
   - 等用户名旁出现对勾后再提交。之后使用同一个小写用户名和管理密码登录 Zone。
3. 设置域名：二选一。
   - 使用 SN 提供的二级域名，形如 `<用户名>.web3.buckyos.ai`。DNS 和证书都不用管。
   - 使用自己的域名，例如 `home.example.com`。“SN 托管”需要在原来的 DNS 服务商添加一条 TXT 和一条 NS 记录，仅适用于子域名。“DNS API”需要填写服务商的 token，由节点写记录，申请方法见 [DNS 服务商接入](dns-providers/README.md)。这两种方式可选择自动签发或上传证书。选择“手工管理”时，由管理员添加记录并上传覆盖 Zone 域名及其一级子域名的证书。激活页会定期检测，通过后即可继续。见 [自备证书](custom-cert.md)。
4. 确认并激活：核对所有者 DID、Zone DID、访问链路。“Agent 使用的本机账号”决定开启了宿主机访问的 Agent 以哪个 Linux 账号在本机执行命令，默认不指定，即 Agent 不能在本机执行命令；选 root 等于让这些 Agent 完全控制这台服务器。

点“激活”后，节点写入身份和配置，开始首次启动。通过 SSH 隧道操作时，结果页可能无法确认启动是否成功；可在浏览器打开 `https://sys.<Zone 域名>/login`，用激活时设置的账号和密码验证。

### 不使用 SN 的离线激活

准备一个自有域名和固定公网 IP，在服务器上执行下面的命令。把 `corp.example.com` 换成实际域名。该域名决定所有者和 Zone 的 DID（`did:web:corp.example.com`），设备 DID 为 `did:web:ood1.corp.example.com`，`admin` 是本地登录名。

```bash
(
  set -e
  sudo systemctl stop buckyos.service
  sudo install -d -m 0700 /root/buckyos-owner-backup
  target=(--root /opt/buckyos --domain corp.example.com --owner-name admin
          --owner-key-backup /root/buckyos-owner-backup/corp-owner.pem)
  sudo /opt/buckyos/bin/buckyos provision check "${target[@]}"
  sudo /opt/buckyos/bin/buckyos provision activate "${target[@]}"
  sudo /opt/buckyos/bin/buckyos provision status --root /opt/buckyos
)
```

`check` 只读检查参数、安装目录和所有者私钥的备份位置。`activate` 在终端提示输入管理员密码，生成身份，并独占创建私钥备份文件。将备份转移到所有者控制的离线介质。无人值守部署可用 `buckyos --non-interactive --yes --input <私密输入文件> provision activate --root … --owner-key-backup …`。输入文件权限设为 `0600`，含 `domain`、`owner_name` 和 `admin_password`，路径参数仍在命令行传入。

`status` 的 `state` 为 `configured` 表示本机首启材料通过检查。若服务器已有 Web 服务，先按下文把网关的测试入口设在回环端口。准备就绪后运行 `sudo systemctl start buckyos.service`，再从公网验证 DNS、证书和登录。

离线激活只在本机写身份和配置。`--public-ip` 生成 DNS 记录说明，管理员仍须在权威 DNS 中将 `corp.example.com` 和 `*.corp.example.com` 指向公网入口。若不用通配记录，就分别配置 `sys`、`ood1` 和需要对外开放的应用子域名。IPv4 用 A，提供公网 IPv6 服务时再加 AAAA。默认网关监听 HTTP 80，离线 Zone 可以在同一个 cyfs-gateway 上启用 HTTPS。

#### 用网关的 ACME 客户端签发 HTTPS 证书

以下以权威 DNS 托管在 GoDaddy 的 Zone 为例。把示例域名和联系邮箱换成自己的值。DNS-01 通过公开的 TXT 记录完成验证，签发和续期期间节点要能访问 GoDaddy、权威 DNS 和 Let's Encrypt。激活页和桌面的域名托管设置不管理这份本机配置。

1. 按 [GoDaddy 接入说明](dns-providers/godaddy.md) 申请 Personal Access Token。在服务器上创建仅 root 可读写的凭据文件，保存在网关配置目录以外。

   ```bash
   sudo install -d -m 0700 /opt/buckyos/security/dns_credentials
   sudoedit /opt/buckyos/security/dns_credentials/corp-godaddy.json
   sudo chmod 0600 /opt/buckyos/security/dns_credentials/corp-godaddy.json
   ```

   在编辑器中填入以下 JSON，将占位值换成 token。续期时网关会重新读取这个文件。

   ```json
   {"schema":"buckyos.dns_credential.v1","provider":"godaddy","fields":{"access_token":"<GoDaddy PAT>"}}
   ```

2. 将下面的配置合并到 `/opt/buckyos/etc/post_gateway.yaml`。新安装的模板里只有一个空映射 `--- {}`，可直接用下例替换。已有配置时保留其他监听器和路由。文件在自动生成的 `node_gateway.json` 之后加载。根域和通配名分别签发，TLS 入口也要列出这两个名字。

   ```yaml
   acme:
     account: "admin@example.com"
     issuer: "https://acme-v02.api.letsencrypt.org/directory"
     dns_providers:
       dns-api:
         credential_path: /opt/buckyos/security/dns_credentials/corp-godaddy.json
     hosts:
       - {host: "corp.example.com", challenge_type: dns-01, dns_provider: dns-api}
       - {host: "*.corp.example.com", challenge_type: dns-01, dns_provider: dns-api}
   stacks:
     enterprise_https:
       protocol: tls
       bind: "[::]:443"
       hosts: ["corp.example.com", "*.corp.example.com"]
       alpn_protocols: ["h2", "http/1.1"]
       hook_point:
         main:
           blocks:
             default:
               block: 'return "server node_gateway";'
   ```

   网关会先等待权威服务器提供挑战 TXT。如果 CA 仍读到先前缓存的 NXDOMAIN，可在 `credential_path` 同级加 `propagation_delay_secs`，按该域名的 DNS 负缓存时间设置额外等待秒数。

3. 网关已运行时重新加载配置。等待签发后，从能访问公网的机器验证根域和通配证书，并核对返回的 Zone、设备 DID。用 `https://sys.corp.example.com/login` 登录桌面。

   ```bash
   # 服务器上
   sudo /opt/buckyos/bin/cyfs-gateway/cyfs_gateway reload
   # 公网客户端，curl 同时验证证书链和主机名
   curl -fsS https://corp.example.com/.well-known/did.json
   curl -fsS https://ood1.corp.example.com/.well-known/did.json
   curl -fsS -o /dev/null https://sys.corp.example.com/login
   for host in corp.example.com sys.corp.example.com; do
     openssl s_client -connect "$host:443" -servername "$host" </dev/null 2>/dev/null |
       openssl x509 -noout -issuer -dates -ext subjectAltName
   done
   ```

#### 同机已有 nginx 站点

1. 在激活后首次启动网关**之前**安排端口。nginx 继续占用公网 80、443，在 `post_gateway.yaml` 的 `stacks` 下给已有的 `zone_gateway_http` 设置 `bind: "127.0.0.1:18080"`，上述 TLS 栈则先监听 `127.0.0.1:18443`。DNS-01 可在这时完成签发。
2. 按 nginx 的 `server_name`、证书、跳转和上游逐站迁移。旧应用可以放在仅监听回环地址的 HTTP 后端，由 cyfs-gateway 按域名转发。保留原证书的续期任务和验证路径，旧域名继续用自己的证书。用 `curl --connect-to www.example.net:443:127.0.0.1:18443 https://www.example.net/` 逐站对照现网的状态码、Location、内容和证书，HTTP 用同样的方式测试 18080。
3. 验证后保存已测的高端口配置，停 nginx，新增独立名称的公网 HTTP/TLS 监听器，复用已测试的路由和证书，重新加载网关。运行中的 TCP/TLS 监听器不能通过 reload 就地改绑端口。公网复测通过后再禁用 nginx 的开机启动。如需回退，恢复高端口配置并重新加载网关，确认公网端口释放后启动 nginx。

HTTP 80 上的浏览器跳转需要单独配置。为站点配置重定向时保留原路径和查询串，并限定在已配置的主机名上。根域或 `www` 用于官网时，保留 `sys.<域名>/login`、DID 解析入口（`/.well-known/`、`/1.0/identifiers/`）和 `/kapi/` 等系统路由，再将官网页面转给应用。最后从公网另行确认云安全组、防火墙允许所需的 TCP 端口，特别是 RTCP 2980。

## 按需禁用系统服务

以 Zone 管理员身份登录桌面，打开“应用服务”里的“系统服务”，在目标服务上选“禁用”。变更需要控制面板的 sudo 授权，按提示用管理员密码确认。开关对整个 Zone 生效，重启后仍然有效。

如果 Zone 主要通过 AICC 调用外部模型，可以保留 `aicc`，逐项检查其余服务是否仍有用户、应用或 Agent 在用。开关只控制选中的服务，依赖它的应用可能继续发起请求。先等相关任务完成再禁用，以免中断请求。

| 可选框架服务 | 禁用的影响 |
| --- | --- |
| `aicc` | AI 中心和应用无法通过这个 Zone 调用模型，OpenAI 和 Anthropic 兼容接口也会停止服务 |
| `local-models` | 暂停本地模型实例，停止分配新实例。已经开始的后台部署或下载可能继续。使用本地推理时应保留 |
| `msg-center` | 消息和通知不可用，包括 AICC 的供应商余额耗尽通知 |
| `aiworkspace` | AI 工作区不可用 |
| `homestation` | HomeStation 的发布、订阅和跨 Zone 访问不可用 |
| `repo-service` | 包的上架、从本 Zone 的仓库安装包和分发扩展工具受影响 |

只有表中的六个框架服务可以禁用。所有内核服务都受保护，包括 `verify-hub`、`scheduler`、`task-manager`、`kmsg` 和 `workflow`。框架服务中的 `control-panel` 和 `nfs-server` 也受保护。前者提供桌面和管理入口，后者提供文件和对象存储。AICC 依靠 `task-manager` 管理任务，用 `nfs-server` 保存生成的媒体文件。

页面显示的是已保存的设置。调度器和节点还需要时间撤下网关路由、停止进程。例如禁用 `homestation` 后，在服务器上检查服务发现和监听端口。

```bash
sudo /opt/buckyos/bin/buckyos --yes system-config get services/homestation/info
sudo ss -H -ltnp 'sport = :4130'
```

等待 `node_list` 为空、4130 端口没有监听进程，再核验保留的业务，例如通过 AICC 调用一次平时使用的模型。其他服务的端口见[路径与端口](paths-and-ports.md)。

禁用后程序、配置和数据都保留。需要恢复时，在同一处选“启用”，等 `node_list` 重新列出服务所在的节点后验证业务。

## 加入更多节点（规划）

> **规划（部分实现）：** 向已有 Zone 加入节点、组成 3 个或更多 OOD 的集群还不能使用。激活页和 `buckyos provision activate` 都只创建一个 OOD（`ood1`），Desktop 里“集群管理”显示的拓扑是只读的。多 OOD 已经实现了哪些部分，见 [BuckyOS 企业版](README.md)。

## 升级

升级前先按 [关键数据与备份恢复](backup-and-key-data.md) 做一次备份。

从源码安装的服务器，在构建机完成新版本构建。服务器保留同一 SSH 会话，先备份激活页的网络配置并停止服务。下例使用默认的运行时和密钥目录。

```bash
upgrade_dir=$(sudo mktemp -d /root/buckyos-upgrade.XXXXXXXX) && (
  set -e
  active_config=/opt/buckyos/bin/node-active/active_config.json
  if sudo test -f "$active_config"; then
    sudo cp -p "$active_config" "$upgrade_dir/"
  fi
  sudo systemctl stop buckyos.service
)
```

在构建机执行第 2 步的两条 `buckyos-install` 命令。两条均成功后，回到原服务器终端。安装会替换 `bin/node-active/`，先还原原网络的激活页配置，再使用刚装入的 updater 检查应用兼容性并迁移。以下按企业版默认的 `full` 执行；如果 `etc/product.json` 中的 `edition` 是 `lite`，将 `edition` 改为 `lite`。自定义密钥目录时相应修改 `--security-root`。

```bash
(
  set -e
  root=/opt/buckyos
  edition=full
  if sudo test -f "$upgrade_dir/active_config.json"; then
    sudo cp -p "$upgrade_dir/active_config.json" "$root/bin/node-active/"
  fi
  updater="$root/bin/node-updater/node_updater"
  build=$(sudo "$updater" --version)
  args=(--root "$root" --target-build "$build" --profile "$edition" --security-root "$root/security")
  sudo "$updater" preflight "${args[@]}" --mode interactive --result "$upgrade_dir/preflight.json"
  sudo "$updater" migrate "${args[@]}" --mode interactive --result "$upgrade_dir/migrate.json"
  sudo systemctl start buckyos.service
  sudo systemctl is-active --quiet buckyos.service
  sudo "$updater" record-install --root "$root" --target-build "$build"
)
```

`preflight` 检查已安装应用能否在新版本上加载。`migrate` 成功后才启动服务，随后 `record-install` 记录本次安装完成的版本，供“设置”和 `buckyos system info` 显示。检查或迁移失败时，服务保持停止。查看 `$upgrade_dir` 下的结果文件，按照 `recovery` 指示恢复旧程序或从备份恢复。

`status` 是 `unsupported_schema` 表示数据不是这个版本能读的格式，数据保持原样，结果里的 `advice` 说明该怎么办：

- `uninstall_pre_release`：数据是正式发布前的构建（内部测试版、开发构建）写下的。第一个正式发布版（0.7.0）是升级的起点，更早的数据不能升级，也不能用 `node_updater export` 备份后恢复到正式版。按下文“卸载”删除旧版本和它的运行时目录，再安装正式发布版并重新激活；个人文件（`data/home/<用户>/` 下自己放的文件）需要保留的，删除前先拷到别处。
- `upgrade_buckyos`：数据是更新的 BuckyOS 写下的，要安装那个版本或更新的版本。

用系统包安装的，安装新版本的包即可，包的安装脚本会检查兼容性并迁移数据。

用官方安装器安装的，重新运行同一条安装命令就是升级：它下载并校验新版本，用 `node_updater preflight` 检查已装应用的兼容性（有应用无法加载时，交互运行会询问是否继续，`--silent` 时直接中止，服务器不受影响），停止服务后运行 `node_updater migrate`，再替换程序文件并启动。中途被打断时，再运行一次同样的命令会从记录的阶段接着做。`--auto-update` 适合放进自己的定时任务。

## 卸载

身份文件都在运行时目录里，只删除程序文件不会让节点回到未激活状态。想让节点重新激活成另一个 Zone，用 `node_updater reset`（见 [关键数据与备份恢复](backup-and-key-data.md)），不必卸载。

确定不再需要这台节点上的 Zone 时，先备份，再停用服务、删除应用容器和卷，最后删除运行时目录：

```bash
sudo systemctl disable --now buckyos.service
sudo rm -rf /etc/systemd/system/buckyos.service /etc/systemd/system/buckyos.service.d
sudo systemctl daemon-reload
sudo docker rm -f $(sudo docker ps -aq --filter label=buckyos.app_instance_id)
sudo docker volume rm $(sudo docker volume ls -q --filter name=buckyos-instance-) buckyos-tools
sudo rm -rf /opt/buckyos
```

用系统包安装的，在第三行之后用 `apt remove buckyos`（或 `rpm -e buckyos`）删除包。用官方安装器安装的，可以改用它附带的卸载脚本 `uninstall.sh`：默认停止并删除服务、结束进程、删除应用容器和程序文件，保留数据、配置和身份；加 `--delete-data` 另外删除数据，身份仍保留；`--dry-run` 只列出会删除什么。

## 查看状态与排查

先看服务是否在运行：

```bash
systemctl status buckyos.service
```

`buckyos` 命令行工具在服务器上以本节点的设备身份运行，需要 root 读取设备私钥；非交互运行时要加 `--yes` 确认使用设备身份：

```bash
sudo /opt/buckyos/bin/buckyos --yes system info      # 版本、构建号、发布通道
sudo /opt/buckyos/bin/buckyos --yes system status    # 主机资源和已配置的服务
sudo /opt/buckyos/bin/buckyos --yes log services     # 有日志的服务
sudo /opt/buckyos/bin/buckyos --yes log query --service node_daemon --level error --limit 100
sudo /opt/buckyos/bin/buckyos --yes log export --services scheduler,node_daemon --path /root/logs.zip
sudo /opt/buckyos/bin/buckyos --yes diagnostic collect --services scheduler,node_daemon
```

`system status` 的 `state` 来自主机的 CPU、内存、磁盘，服务列表只列出已配置的服务，每一项的状态都是 `unknown`，不能用来判断单个服务是否正常；判断服务要看日志。`diagnostic collect` 创建一个收集诊断包的任务并等它完成，结果里的 `bundle_id` 用 `diagnostic export <bundle_id> --path <文件>` 导出，诊断包保留 1 小时。`log` 和 `diagnostic` 输出的内容已经脱敏，可以发给支持人员。

原始日志在 `/opt/buckyos/logs/<服务>/`，例如 `logs/node_daemon/node_daemon.<进程号>.log`。要调整日志级别，新建 `logs/log_settings.cfg`（TOML），在 `[default]` 或以服务名命名的节里设 `level`，服务下次启动时生效。

常见情况从这里查起：

- 打不开激活页：`buckyos.service` 是否在运行；节点是否已经激活过（激活后 3182 关闭）；SSH 隧道是否还连着。
- 激活后打不开域名：激活结果页会提示是节点没启动完成、域名还没解析，还是证书或转发没就绪。和服务器在同一个局域网时，路由器可能不支持从内网访问自己的公网地址，换手机流量试一下。
- 旧版 CLI 离线激活后，调度器首启报 `start_config.json requires schema buckyos.start_config.v1`：先停止服务，用修正后的 `provision status` 检查。若唯一问题是 `security/start_config.json` 缺少 `schema`，以 root 在私密目录备份该文件，仅在 JSON 顶层补上 `"schema": "buckyos.start_config.v1"`，保留其余字段及 `0600` 权限。再次检查为 `configured` 后启动。已有其他 schema 值或同时有身份、签名错误时，应按相应错误排查，保留原身份和恢复密钥。
- 域名和证书：网页激活并配置了域名托管的 Zone，可在桌面“设置”>“Zone 配置”>“域名与证书”查看检测结果，解决签发失败的原因后点“重新申请”。离线激活并直接配置网关的 Zone，可通过 cyfs-gateway 日志、权威 DNS 和公网 TLS 握手检查签发进度。
- 端口：服务器上用 `sudo ss -ltnp` 核对监听进程。需要 RTCP 直连时，从另一公网网络执行 `nc -vz -w 5 corp.example.com 2980`；本机能连而公网超时，再检查云安全组、网络 ACL 和主机防火墙。
- Agent 或脚本应用部署失败：按“容器镜像”一节核对本机架构对应的镜像；使用带镜像清单的安装包时，检查 node-daemon 加载配套镜像的日志。

## 对应实现

- `src/kernel/node_daemon/`：node-daemon；`src/active_server.rs` 是激活服务（端口 3182），`src/paios_images.rs` 是容器镜像的查找
- `src/kernel/node_active/`：激活页前端，文案在 `res/zh.json`
- `src/kernel/node_daemon/src/domain/`：自有域名的检测、DNS 记录写入和证书来源
- `src/kernel/node_updater/`：升级时的兼容性检查与数据迁移（`preflight`、`migrate`）、安装记录（`record-install`），以及备份恢复
- `src/kernel/buckyos-api/src/completed_install.rs`、`src/kernel/sys_config_service/src/install_info.rs`：安装记录与显示的版本
- `src/bucky_project.yaml`：安装的模块和数据路径，`buckyos-install` 和打包都读它
- `src/buckyos-build.py`：BuckyOS 的构建入口
- `../buckyos-devkit/src/install.py`、`../buckyos-devkit/pyproject.toml`：`buckyos-install` 的实现，以及 `buckyos-build` 等命令的入口
- `src/make_config.ts`：生成 `release`、`nightly` 网络配置
- `../buckyos-base/src/buckyos-kit/src/machine_config.rs`：`etc/machine.json` 的读取和默认值
- `make_local_pkg.py`、`src/publish/`：打 `.deb`、`.rpm` 包，安装脚本在 `src/publish/deb_pkg/`
- `../buckyos-websdk/cli/modules/provision.ts`、`../buckyos-websdk/src/provision_activate.ts`：`buckyos provision` 离线激活
- `src/kernel/buckyos-api/src/device_identity.rs`、`src/kernel/scheduler/src/system_config_builder.rs`：调度器首启时校验的启动配置格式
- `../buckyos-websdk/cli/modules/system.ts`、`log.ts`、`diagnostic.ts`：`buckyos system`、`log`、`diagnostic` 命令
- `src/kernel/scheduler/src/system_config_agent.rs`：ZoneGateway 443 端口（`zone_tls`）的生成条件
- `src/frame/desktop/src/app/app-service/`、`src/frame/control_panel/src/system_services.rs`：系统服务开关与授权
- `src/kernel/scheduler/src/scheduler.rs`、`src/kernel/node_daemon/src/kernel_mgr.rs`：系统服务的调度和启停
- `src/rootfs/etc/cyfs_gateway.yaml`、`boot_gateway.yaml`：网关配置的加载顺序、默认 HTTP 监听器和系统路由
- `../cyfs-gateway/src/components/cyfs-gateway-modules/src/acme_dns_api_provider.rs`、`../cyfs-gateway/src/components/cyfs-dns-provider/src/services/godaddy.rs`：网关 ACME 客户端的 DNS-01 挑战和 GoDaddy API 实现
- `src/frame/desktop/src/app/settings/components/domain/`：Desktop 的“域名与证书”
- `../buckyos-base/src/buckyos-kit/src/log_util.rs`：日志目录与 `logs/log_settings.cfg`

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [BuckyOS 企业部署指南（设计稿）](../../../design/sdk/buckyos-deploy.md)
