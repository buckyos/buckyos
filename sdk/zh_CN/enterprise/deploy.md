# 企业部署指南

本文写给在 Linux 服务器上部署 BuckyOS 的系统集成商和管理员：服务器要满足什么条件，怎样从源码构建并安装、激活、升级和卸载，出了问题从哪里查起。读完可以把一台服务器装成一个能登录使用的 Zone。各发行版的区别见 [BuckyOS 企业版](README.md)。

## 整体过程

一台装好 BuckyOS 的服务器上只有一个系统服务 `buckyos.service`，它运行 `node_daemon`。node-daemon 是每个节点上的收敛进程：读取本节点应有的配置，把各个系统服务和应用拉到目标状态。程序和数据都在运行时目录 `/opt/buckyos/` 下，各子目录的用途见 [路径与端口](paths-and-ports.md)。

部署分三步：

1. 安装。程序文件放进 `/opt/buckyos/`，注册并启动 `buckyos.service`。
2. 激活。节点还没有所有者时，node-daemon 在 3182 端口提供激活页。激活就是为这个节点绑定所有者、身份和域名，节点因此成为一个新 Zone 的 OOD（承载核心服务的节点）。激活后 3182 端口关闭。
3. 登录使用。首次启动大约需要 2 分钟，之后用浏览器打开 Zone 的域名，以所有者的用户名和激活时设置的密码登录。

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

服务器还要能访问外网：下载容器镜像和扩展工具、连 SN、向 Let's Encrypt 申请证书；DNS 选“DNS API”时还要能访问 DNS 服务商的 API 和权威 DNS 的 53 端口。80、443、2980 以外的端口都不要对公网开放，完整的端口表见 [路径与端口](paths-and-ports.md)。

## 安装

公开仓库提供的安装方式是从源码构建：在一台构建机上构建，再通过 SSH 装到服务器上。这样集成商也可以先审查源码，再用自己认可的工具链构建。

### 1. 构建

构建机用一台与服务器同架构的 Linux，因为构建结果里带有构建机上的 Deno。`buckyos`、`cyfs-gateway`、`buckyos-websdk` 三个仓库检出到同一个父目录，在 `buckyos` 仓库根目录运行 `python3 devenv.py --skip-buckyos-dir` 准备工具链（`--skip-buckyos-dir` 表示不在构建机上创建运行时目录）。依赖清单和各构建参数见 [搭建开发环境](../dev-environment.md) 的“从源码构建 BuckyOS”。然后：

```bash
cd cyfs-gateway/src && uv run buckyos-build --app=cyfs-gateway amd64
cd ../../buckyos/src && uv run buckyos-build.py amd64
```

ARM64 把 `amd64` 换成 `aarch64`。构建结果在两个仓库的 `src/rootfs/` 下。

### 2. 复制到服务器

`deploy` 是服务器上有免密 sudo 的 SSH 账号。先装 `buckyos`，再装 `cyfs-gateway`：

```bash
cd buckyos/src
uv run buckyos-install --app=buckyos --remote <服务器> --ssh-user deploy --sudo --target-rootfs /opt/buckyos
cd ../../cyfs-gateway/src
uv run buckyos-install --app=cyfs-gateway --remote <服务器> --ssh-user deploy --sudo --target-rootfs /opt/buckyos
```

目标目录不存在或为空时，`buckyos-install` 走全新安装：复制程序文件，并初始化数据目录；目录里已有安装时，只覆盖程序文件。它不注册系统服务、不启动、不激活，也不检查应用兼容性、不迁移数据。不要加 `--all` 或 `reinstall`：它们会清理并重新初始化，删掉身份、配置和运行数据。

### 3. 网络配置

在构建机的 `buckyos/src` 下生成网络配置：

```bash
deno run -A make_config.ts release --rootfs /tmp/buckyos-init
```

把生成的 `etc/machine.json`、`etc/product.json` 和 `bin/node-active/active_config.json` 复制到服务器 `/opt/buckyos/` 下的同名位置。`release` 指 `buckyos.ai` 网络，`nightly` 指 `buckyos.io` 网络。备份只能恢复到同一个网络的节点上，所以一个组织里的服务器要用同一种配置。

### 4. 容器镜像

node-daemon 不会自己拉取镜像。在服务器上拉取应用和 Agent 的运行环境与扩展工具镜像，ARM64 把 `amd64` 换成 `aarch64`：

```bash
sudo docker pull paios/aios:latest-amd64
sudo docker pull paios/exttool:latest-amd64
```

没有这两个镜像时，系统服务照常运行，但 Agent 和脚本应用无法部署。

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

想以系统包的形式分发，可以在构建机的仓库根目录用 `make_local_pkg.py build-pkg` 打出 `.deb`（加 `--format rpm` 打 `.rpm`），文件名形如 `buckyos-linux-amd64-<版本>.deb`。这种包的安装脚本会创建上面的 `buckyos.service` 并启动它，升级时先检查应用兼容性、再迁移数据。它不带网络配置，安装后同样按第 3 步放好，再重启服务。卸载时，`.deb` 没有卸载脚本，`apt remove` 只删除包里的文件，`buckyos.service` 仍然启用着；`.rpm` 卸载时会停用服务，但单元文件留在原处。两种都要按“卸载”一节手工清理。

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
2. SN(BNS) 账号：注册新账号要填用户名、电子邮箱、邀请码和管理密码（之后登录 Zone 也用它），并生成 12 个单词的助记词。助记词是恢复所有者身份的唯一方式，按顺序抄下来保存好。BNS 是 BuckyOS 的去中心名字系统，用户名就是所有者在 BNS 上的名字。已经注册过的，点“我已经注册过”，输入用户名、密码和助记词。
3. 设置域名：二选一。
   - 使用 SN 提供的二级域名，形如 `<用户名>.web3.buckyos.ai`。DNS 和证书都不用管。
   - 使用自己的域名，例如 `home.example.com`。再选 DNS 由谁管理：“SN 托管”只要在原来的 DNS 服务商加一条 TXT 和一条 NS 记录，不支持根域名；“DNS API”填 DNS 服务商的 token，由节点写记录、续期证书，各家怎么申请见 [DNS 服务商接入](dns-providers/README.md)；“手工管理”自己添加记录，并上传通配证书。证书可以选“自动签发和续期”（Let's Encrypt），也可以“上传自有证书”，见 [自备证书](custom-cert.md)。页面每 10 秒检测一次，全部通过才能继续。
4. 确认并激活：核对所有者 DID、Zone DID、访问链路。“Agent 使用的本机账号”决定开启了宿主机访问的 Agent 以哪个 Linux 账号在本机执行命令，默认不指定，即 Agent 不能在本机执行命令；选 root 等于让这些 Agent 完全控制这台服务器。

点“激活”后，节点写入身份和配置，开始首次启动。通过 SSH 隧道激活时，结果页可能显示无法确认启动成功，这是正常的：直接用浏览器打开 Zone 的域名确认。

### 不使用 SN 的离线激活

网页激活一定要有 SN 账号。完全不用 SN 时，在服务器上用命令行激活，得到一个 `did:web:<域名>` 的 Zone，接入方式固定为“固定公网 IP”：

```bash
sudo systemctl stop buckyos.service
sudo /opt/buckyos/bin/buckyos provision check --root /opt/buckyos \
  --domain corp.example.com --owner-name admin \
  --owner-key-backup /secure-backup/corp-owner.pem
sudo /opt/buckyos/bin/buckyos provision activate --root /opt/buckyos \
  --domain corp.example.com --owner-name admin \
  --owner-key-backup /secure-backup/corp-owner.pem
sudo systemctl start buckyos.service
```

`check` 只检查参数和目标目录，不写任何东西。`activate` 生成所有者和设备的密钥，把所有者私钥写到 `--owner-key-backup` 指定的新文件（目录要已存在），管理员密码在终端里输入。先停掉服务，是为了避免同时有人通过激活页激活这个节点。之后可以用 `buckyos provision status --root /opt/buckyos` 检查离线激活写下的文件是否完整。

这种 Zone 不配置 DNS，也没有 HTTPS 入口：

- 域名的 A/AAAA 记录要自己添加；`--public-ip` 只用来生成记录说明。
- ZoneGateway（Zone 的对外入口）只在 80 端口提供 HTTP，不监听 443。
- 激活后也不能在“设置”里改用 SN 托管、DNS API 或上传证书，那里只对激活时配置了域名托管的 Zone 起作用。

需要 HTTPS 时，只能在 BuckyOS 之外自己提供，例如在服务器前面放一个持有该域名通配证书、终止 TLS 后转发到 80 端口的反向代理。

## 加入更多节点（规划）

> **规划（部分实现）：** 向已有 Zone 加入节点、组成 3 个或更多 OOD 的集群还不能使用。激活页和 `buckyos provision activate` 都只创建一个 OOD（`ood1`），Desktop 里“集群管理”显示的拓扑是只读的。多 OOD 已经实现了哪些部分，见 [BuckyOS 企业版](README.md)。

## 升级

升级前先按 [关键数据与备份恢复](backup-and-key-data.md) 做一次备份。

从源码安装的服务器，用新的构建结果更新：

```bash
sudo systemctl stop buckyos.service
# 在构建机上，用安装时同样的两条 buckyos-install 命令复制新文件
B=$(sudo /opt/buckyos/bin/node-updater/node_updater --version)
sudo /opt/buckyos/bin/node-updater/node_updater migrate --root /opt/buckyos \
  --target-build "$B" --profile full --security-root /opt/buckyos/security \
  --mode interactive --result /root/migrate-result.json
sudo systemctl start buckyos.service
sudo /opt/buckyos/bin/node-updater/node_updater record-install --root /opt/buckyos --target-build "$B"
```

`buckyos-install` 只复制文件，所以数据迁移要自己运行：`migrate` 把数据转换到新版本的格式，结果文件里 `status` 是 `success` 才能启动服务；失败时结果里的 `recovery` 说明数据是否保持原样，这时先恢复旧版本的程序文件，或者从备份恢复。`--profile` 填 `etc/product.json` 里的版本类型（没有这个文件时是 `full`）。`record-install` 记下这次安装已完成，“设置”和 `buckyos system info` 显示的版本才会更新。这条路线不检查已装应用能否在新版本上加载，开发包所用 SDK 低于新系统要求的应用，升级后会无法加载。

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
- 域名和证书：以所有者登录 Zone 的桌面（Desktop，浏览器里打开的 BuckyOS 桌面），在“设置”>“Zone 配置”>“域名与证书”里看各项检测和证书状态。证书一直申请不下来时系统会停止申请，解决原因后点“重新申请”。
- 端口：在服务器上用 `ss -ltn` 看 80、443、2980 是否在监听，再从外网确认防火墙放行。
- Agent 或脚本应用部署失败：检查服务器上是否有 `paios/aios`、`paios/exttool` 两个镜像。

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
- `../buckyos-websdk/cli/modules/system.ts`、`log.ts`、`diagnostic.ts`：`buckyos system`、`log`、`diagnostic` 命令
- `src/kernel/scheduler/src/system_config_agent.rs`：ZoneGateway 443 端口（`zone_tls`）的生成条件
- `src/frame/desktop/src/app/settings/components/domain/`：Desktop 的“域名与证书”
- `../buckyos-base/src/buckyos-kit/src/log_util.rs`：日志目录与 `logs/log_settings.cfg`

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [BuckyOS 企业部署指南（设计稿）](../../../design/sdk/buckyos-deploy.md)
