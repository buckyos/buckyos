# BuckyOS里的Path

## 应用服务视角

应用看到的Path是一个在标准的linux FS，我们在标准的linux FS上做的扩展有

> Agent 是独立身份，不等同于 App。`AgentSpec.binding` 把 AgentDID/AgentId 绑定到普通
> App 的 AppInstanceId + service_name。Jarvis RootFS 模板的 AppId 是
> `jarvis.buckyos.bns.did`；基于模板创建的每个 Agent 由 OpenDAN 加载，构造 App 的 AppId 等于其 AgentId。

/opt/buckyos/bin/$appid ：我们鼓励应用开发把二进制文件放在这个目录，这样脱离容器运行时改动也很小（比如容器变成了VM）

/tmp/ => /tmp/buckyos/$appid : App临时数据,有读写权限
/config/* =>  buckyos的system_config : 只读,扩展的system config配置读取,遵循system_config配置。写入需要通过SDK API
    /config/boot/config => buckyos的system_config的/boot/config
/home/$username/ => cyfs://$zone_id/home/$username : 用户home目录，根据配置通常是只读或不可访问, 
/home/$username/.local/share/$appid => cyfs://$zone_id/home/$username/.local/share/$appid ：app有读写权限的永久数据区，谨慎写入。会在app卸载时用户可选删除。新开发的 App 不在这里保存业务数据，改用声明的应用对象桶（见下文「数据放在哪里」）
/home/$username/Apps/<App>/<桶>/ 、/home/$username/Collected/<App>/<桶>/ ：nfs-server 把用户 `documents` / `collected` 档的数据桶只读投影到这里（不是真实目录；删除文件 = 在桶里解绑）
/mnt/alice.bns.did/pub/ => cyfs://alice.bns.did/pub/ ：buckyos支持的internet filesystem,由另一个zone配置权限
/srv/library/ => cyfs://$zone_id/srv/library/ : zone级别的库数据，对zone外不可见，zone内默认所有用户都有读写权限，但是只对自己创建的文件有删除权限
/srv/publish/ => cyfs://$zone_id/srv/publish/ : zone级别的分享数据，通常只读
/home/$username/shared/ =>cyfs://$zone_id/home/$username/shared/ : 用户级别的分享数据，通常只读

> 用户存储配额由res_pool管理,各目录的实际可用空间受用户res_pool配置限制

### Docker Worker Volume 视角

Docker App 和 Agent/Script Worker 默认将宿主 `$BUCKYOS_ROOT/etc/` 只读映射到
`/opt/buckyos/etc/`。AppService runtime 从 `machine.json` 读取 `web3_bridge`、`force_https` 等机器策略，
身份和启动凭据仍由应用环境变量提供。缺少 `machine.json` 时 runtime 使用默认机器策略。
`security/` 不挂载。启动配置 `start_config.json`、开发 CA 私钥 `ca_key.pem` 和包含私钥或 API 凭据的
开发模板 `scheduler/boot.template.toml` 放在 security 根目录，默认 `$BUCKYOS_ROOT/security/`。
自有域名的 DNS 服务商 token 在 `$BUCKYOS_ROOT/security/dns_credentials/<credential_id>.json`（0600，目录 0700，只在本节点），
Zone 域名的证书公开部分在 `$BUCKYOS_ROOT/local/identity/<域名>/` 与 `_.<域名>/`（`server.fullchain.pem`、`server.meta.json`），
私钥在 `$BUCKYOS_ROOT/security/` 的同名目录（`server.private.pem`，0600）；
`server.meta.json` 的 `renewal.manager` 为 `manual` 时是用户上传的，系统不续期、不覆盖。
托管信息 `domain_hosting` 在 `start_config.json` 里，首次启动后以 system-config 的 `system/domain_hosting` 为准，见 [关键数据](key%20data.md)。
Rust 服务和备份脚本支持 `BUCKYOS_SECURITY_ROOT`；显式目标目录的配置生成器使用目标下的 `security/`。
公开基础模板仍在 `etc/scheduler/`，scheduler 优先读取 security 中的私有模板。
已有安装在开放 `etc/` 前须迁走敏感文件，并恢复公开基础模板；node-daemon 检测到 `etc/start_config.json`
或 `etc/ca_key.pem`、基础模板中含 PEM 私钥时会拒绝创建容器。更新 node-daemon 后需重建已有容器，
并更新容器内使用 `buckyos-api` 的程序；OpenDAN 需要重建 `paios/aios` 镜像。

正式 Docker 模式下,App/Agent 还会看到两类不属于用户 home 数据的运行卷:

```
/opt/buckyos/instance => 每个 app instance 私有 Docker volume,读写+可执行
/opt/buckyos/tools    => 节点共享工具卷 buckyos-tools,只读+可执行(Linux 上就是 $buckyos_root/tools)
```

Agent 容器另有两组只读 bind mount(普通 script 容器没有):

```
/opt/buckyos/libexec/buckyos-tool/{cli,dist,src,package.json,distribution.json}
                          => $buckyos_root/libexec/buckyos-tool/ 同名项,宿主 BuckyOS Tool 脚本与 SDK
/mnt/buckyos/agent_skills => 已安装的 pkg_list.agent_skills 子包(仅声明了该子包时)
```

宿主 Tool 的 `runtime/`(宿主 Deno)不挂入;容器内 `buckyos` 命令和 `buckyos-agent` 工具用镜像自带的 Deno 运行这些挂载的脚本,源码与宿主系统同版本。

/opt/buckyos/instance 用来保存容器运行期需要写入、但不应进入用户数据目录的内容,例如:

- `/opt/buckyos/instance/pkg/`: package 工作副本
- `/opt/buckyos/instance/.sync/`: package 同步元数据
- `/opt/buckyos/instance/{deno-cache,uv-cache,uv-python,npm-cache,npm-prefix,pip-cache}`: 依赖缓存(见下文)
- `/opt/buckyos/instance/{media-catalog,browser}`: Agent 的长文档展开目录与常驻浏览器目录(见下文)

OpenDAN 的 Bin 层不在实例卷里:Session Bin 是会话目录的 `.runtime/bin`,Agent Bin 是 AgentRootFS 的 `tools/`,见 [Agent RootFS](opendan/Agent%20RootFS.md) §6。

/opt/buckyos/tools 是节点共享工具卷的只读视图,结构与宿主机 `$BUCKYOS_ROOT/tools` 相同。只有 node_daemon 的 reconciler 写它(`buckyos_api::ext_tools_install`),见 [PIKG 格式 §5.1](pikg/format.md):

- `tools/bin/<launcher>`: 已启用扩展包的工具入口,从自身位置定位 `store/`;BuckyOS 发起的进程排在标准入口之前(host 上由 Node Executor 前置,容器由 `entrypoint.sh` 前置)
- `tools/store/<pkg_id>`: 指向 `versions/` 当前版本的指针(符号链接,Windows 上是 junction)
- `tools/versions/<pkg_id>/<version>-<digest12>/`: 解开的 payload,一旦写好不再改动;保留当前和上一个版本,回退不用下载
- `tools/installs/<pkg_id>.json`: 安装事实(版本、摘要、来源 seed/desired、命令版本),Agent 从这里读
- `tools/current.json`: 已激活版本总表
- `tools/staging/`、`tools/journal.json`、`tools/.lock`: 安装过程用,校验与 smoke 通过才会进入 `versions/`
- `tools/deno-cache`、`tools/uv-cache`: 种子镜像预热的缓存,容器首次启动时由 `entrypoint.sh` 复制进实例卷的依赖缓存(`cp -rn`,只有带种子镜像的节点有)
- `tools/seed/`: 种子镜像带的 ext-core payload,解包后删除

Agent 自己的工具缓存(`DENO_DIR`、`UV_CACHE_DIR`、`UV_PYTHON_INSTALL_DIR`、`NPM_CONFIG_CACHE`、`NPM_CONFIG_PREFIX`、`PIP_CACHE_DIR`,以及 `llm_understand_media` 展开长文档目录的 `LLM_UNDERSTAND_MEDIA_CATALOG_DIR`)不进 `tools/`,`HOME` 不改:

| 形态 | 位置 |
| --- | --- |
| 容器 | `/opt/buckyos/instance/{deno-cache,uv-cache,uv-python,npm-cache,npm-prefix,pip-cache,media-catalog}` |
| 原生私有 runtime(Desktop Lite) | `<AgentRoot>/.cache/{同上}` |
| 节点 runtime(host) | `<账户 home>/.opendan/<agent_id>/cache/{同上}` |

`media-catalog/<源文件对象 id>/` 是转换结果(workflow 步骤缓存)的本地展开,随时可删,下次调用按路径里的对象 id 重建;总量超过 `LLM_UNDERSTAND_MEDIA_CATALOG_MAX_BYTES`(默认 5 GiB)时工具按最近使用时间删旧的。没有这个变量时(单独运行 helper)退到系统临时目录。

Agent 的常驻浏览器(Agent Service 的浏览器模块,见 [Agent Browser Protocol](opendan/protocol/Agent%20Browser%20Protocol.md) §6)的目录同样不进 `tools/`,由 `OPENDAN_BROWSER_DIR` 指定(容器里 `entrypoint.sh` 设置):

| 形态 | 位置 |
| --- | --- |
| 容器 | `/opt/buckyos/instance/browser/{profile,cache,downloads,uploads}`、`browser/chromium.log` |
| 原生私有 runtime、宿主调试 | `<AgentRoot>/.cache/browser/{同上}` |

`profile/` 是浏览器的用户数据目录,里面有这个 Agent 的登录状态:容器重建后仍在,`browser.clear_profile` 删除 `profile/` 和 `cache/`。`downloads/` 是页面下载的文件。`chromium.log` 是最近一次启动的标准错误。各组的标签页列表不在这里,在 `<AgentRoot>/state/browser/groups.json`。节点 runtime(host)上的 Session 没有常驻浏览器。

应用不能把运行时生成物写入 `/opt/buckyos/tools`;需要写入且可执行的内容放到 `/opt/buckyos/instance`。
`/home/$username/.local/share/$appid` 仍是 app 的永久 user/app data,host 上对应
`$buckyos_root/data/home/$username/.local/share/$appid`,不用于承载依赖缓存。
OpenDAN 的 AgentRootFS 独立放在 owner home 的 `agents/` 下，按 AgentId 隔离：
`/home/$username/agents/$agent_id`。
目录名是完整 AgentId（例如 `xiaobai.test.buckyos.io`），不使用含冒号的 `did:web:...` 或短名。
Agent 的 `BUCKYOS_DATA_DIR` 直接指向 AgentRootFS，模板、Session、记忆、工作区和已安装技能都在其中。
当前开发版本直接使用新目录，不自动迁移或读取旧的 `.local/share/<app_id>/agents/<agent_id>`；旧目录不会因此删除。

Agent 创建向导的 `permission_mode` 默认 `read_write`，可选 `read_only`。对应用户 home 的读写 / 只读挂载；AgentRoot 始终可读写，用户选择只读仍可保存 Session、记忆、工作区和技能。实际 Docker Worker 路径带 `/opt/buckyos/data` 前缀：

| 目录 | 容器路径 | 宿主路径 | Agent 权限 |
| --- | --- | --- | --- |
| Owner home | `/opt/buckyos/data/home/<owner>/` | `$BUCKYOS_ROOT/data/home/<owner>/` | `permission_mode` 为 `read_write` 时读写，`read_only` 时只读 |
| AgentRoot | `/opt/buckyos/data/home/<owner>/agents/<agent_id>/` | `$BUCKYOS_ROOT/data/home/<owner>/agents/<agent_id>/` | 始终读写 |
| Agent 私有 storage | `/opt/buckyos/storage/` | `$BUCKYOS_ROOT/storage/apps/<runtime_key>/` | 始终读写，`runtime_key` 为 AppInstanceId 派生的目录键 |

Agent 的 storage 不挂载宿主全局 `storage/`；脚本应用的 Worker 同样只挂 `storage/apps/<runtime_key>/`（#835），原生模式下也只放开这个目录。开启 SELinux 的宿主上，Worker 与 Docker 应用的读写挂载凡是实际位于 `$BUCKYOS_ROOT/data`、实例自己的 logs / storage 或 `/tmp/buckyos/<owner>/<app>` 下的，都以 `rw,z` 挂载（#834、#835）；只读挂载和实际位于 `data` 以外的 Zone 文件夹不改标签，后者读写时若不是 `container_file_t`，启动时打一条 warn 日志。`BUCKYOS_ROOT` 本身可为符号链接，其下 Agent 使用的 home、App 数据、日志与私有 storage 挂载根不能经符号链接重定向。模板声明不能把只读 Owner home 重新开放为可写目录。API 访问还需经过用户与 runtime App 两侧的授权校验。`debug_jarvis.sh` / `opendan --dev` 直接运行在宿主进程环境中，文件访问受宿主进程权限约束，不提供 Docker 的只读挂载隔离。

App 安装时选择的挂载（`ServiceSpecConfig` 的 `data_mount_point` / `external_mount_point`）不写宿主路径：key 是容器里的 Linux 绝对路径，`target_path` 是 `cyfs:///<path>`。node-daemon 启动容器时把它解析到 `$BUCKYOS_ROOT/data/<path>`，并跟随 Files 挂载的链接到外部磁盘或网络共享的真实位置；完整规则见 [App 包配置 §5](sdk/app-package-config.md)。Agent 容器声明的挂载同样写 `cyfs:///`，并继续受上表的 home 边界约束。

当应用关闭兼容性开关后，应用使用buckyos-sdk访问cyfs://,所有的到cyfs://的自动mount都会消失，本地文件读写只有/tmp/会成功

## 单机版特例

单机版(桌面版)不会运行cyfs FUSE daemon,所以直接映射到本地文件系统：
```
cyfs://$this_zone_id/ => $buckyos_root/data/下
```

桌面安装支持的和当前host-node的Home目录的融合，是通过link实现的，比如建立一个软链接
$buckyos_root/data/home/$username/Documents => c:/users/alice/Documents

## 数据放在哪里（服务与 App 通用）

业务数据不再由进程自己在数据目录里写文件：结构化记录进 RDB instance，对象本体进 named store，保留意图用应用对象桶表达
（`design/arch/应用对象桶 Bucket 设计.md`，改造指南 `notepads/done/bucket-migration-todo.md`）。每个要落盘的数据项先回答四问：

| 问 | 答案 | 去处 |
| --- | --- | --- |
| 是结构化业务记录、要按字段查询吗 | 是 | `buckyos-api::rdb_mgr` 的 RDB instance；表里存 ObjId 或 `(bucket_id, key, version)`，不存本机路径。系统服务一个 instance，多用户靠 `owner` 列 |
| 是一个不可变的对象本体（消息、动态、包、便签、快照）吗 | 是 | named store `put_object` + `object` 桶绑定 |
| 是非结构化字节（上传文件、图片、产物、导入目录）吗 | 是 | named store（上传链路 / `put_file`）+ `data` 桶绑定 |
| 必须有文件系统语义吗（用户文件夹、可执行、被外部程序按路径打开、Agent 工作目录） | 是 | 文件系统，并在持久数据格式文档里写明理由 |

- 写进 named store 的每一处都要回答“谁 pin”：某个桶，或处理期间持有的短期 Lease（≤24h）。ObjId 本身不带保留、不带读权。
- 桶在包里声明：App 写 `dapp_meta/app.json` 的 `install_config.buckets`，系统服务写 scheduler `system_config_builder.rs` 里的 `spec_config.buckets`；
  bucket_id 为 `user/<appid>/<user>/<name>` 或 `zone/<appid>/_/<name>`。
- 读取一律 URL 化：浏览器 `/bucket/v1/<bucket_id>/<key>`，Agent / CLI `obj://bucket/<bucket_id>/<key>`。
- `/bucket/v1` 把 HTML、脚本这类会执行的内容当附件下发，要在浏览器里运行的页面不从这里读。
- 仍然使用目录的只有：`/tmp/buckyos/<svc>` 与 cache 分区里可重建的派生物、处理期间的临时文件、用户文件夹（Desktop、Downloads、Files 里的用户目录）、
  Agent 的电脑（AgentRoot、Session 工作目录、`runs/`）、内核层（system-config、`security/`、kmsg 队列）和传统应用的兼容数据目录。
- 本地模型的权重：`$BUCKYOS_ROOT/data/cache/local-models/weights/<cydir 十六进制>/`，上游原名的文件（[本地模型](aicc/local_models.md) §4）。必须是文件，因为引擎（llama-server）按路径打开；放在 cache 分区，因为它随时可以从下载服务重新取；目录按内容 id 命名，权重不变的升级不重下。文件同时以 Local Link 登记进节点的 named store、由安装器 pin 住，不占第二份磁盘；卸载时安装器删掉文件、Local Link 和 pin。

## 文件名规则

BuckyOS 写进 Zone 数据区（`data/`、`storage/`）的文件和目录，名字要在 Linux、macOS、Windows 上都能原样存下来：备份换一台宿主恢复时不改名、不转义，名字的兼容性在写入时就管住。一个“名字”指路径里的一段。

| 编号 | 规则 | 不满足时哪里出问题 |
| --- | --- | --- |
| R1 | 不为空，不是 `.`、`..`，不含 `/`、`\`、空字符 | `/` 和空字符所有系统都放不下，`\` Windows 放不下 |
| R2 | 不含 `< > : " ? *`、竖线和控制字符 | Windows 放不下 |
| R3 | 不以空格或 `.` 结尾 | Windows 会悄悄去掉，变成另一个名字 |
| R4 | 第一个 `.` 之前的部分不是 Windows 的设备名：`CON`、`PRN`、`AUX`、`NUL`、`COM1`–`COM9`、`LPT1`–`LPT9`，不分大小写 | Windows 放不下 |
| R5 | UTF-8 不超过 255 字节 | Linux、macOS 的上限（Windows 按 UTF-16 算 255 个单位，更宽） |
| R6 | 是 Unicode 的 NFC 形式 | macOS 的应用常写 NFD，看起来一样的名字到别的系统上是另一个名字，按路径记下的引用对不上 |
| R7 | 同一个目录下，没有另一个只差大小写或只差规范化形式的名字 | macOS、Windows 默认不分大小写，两个文件只能留下一个 |
| R8 | 整条路径的长度 | 待 T0-11 实测后定（Windows 默认上限 260 个字符，各运行时对长路径的支持不一样） |

**只管新名字。** 新建、上传、建目录、重命名和复制移动的目标名、解压出来的名字，用这套规则。按名字找已有的东西（列目录、读、删、重命名的源名字）只做宽松检查（nfs-server 的 `validate_name`：R1、R5 和内部保留前缀），规则生效前已经存在的不合规文件照样能看见、打开、删除、改成合规的名字。

**两种处理方式：**

- 用户自己输入的名字（新建、重命名、移动的目标名）：不合规就拒绝，说明违反了哪条。nfs-server 返回 `INVALID_ARGUMENT`，带 `reason: "unportable_name"`、`rules`（如 `["R2"]`）、R7 时另带 `conflict`（撞名的那个已有名字）。Agent 的文件工具同样拒绝，把规则编号和说明返回给模型，让它换名字。
- 成批带进来的名字（上传文件和文件夹、解压、复制、下载、消息附件）：用 `fix` 修正后写入，同目录撞名时用 `unique` 编号（`a (2).txt`），并在操作结果里给出新旧对照。nfs-server 的 `commit_file` / `commit_object` 结果带 `name`（最终名字）和 `renamed: [{from, to}]`（只在有改动时出现，路径相对于写入的那个目录，文件夹上传里的每一层都列出）；`open_write` 的 `target.name` 是将要写的名字；复制任务的每一项看 `source_path` 和 `target_path` 的最后一段。

**例外。** nfs-server 的“电脑目录”（realm `host`，宿主机自己的文件，不在 Zone 数据区里）不套这套规则。BuckyOS 管不到的写入（Agent 用命令跑的程序、应用自己写的数据、SMB 客户端）和存量数据，在导出备份时用同一套规则查出来，由用户在系统里改名。R7 在 macOS、Windows 上由文件系统自己保证，只有 Linux 上才多读一次目录。

**函数和测试向量。** 规则只有一份实现，各入口都调用它，不要另写检查：

- Rust：`buckyos_api::portable_name`（`src/kernel/buckyos-api/src/portable_name.rs`）：`check(name)` 返回违反的规则（R1–R6），`conflict(name, siblings)` 查 R7，`fix(name)` 给出合规的名字（合规的原样返回），`unique(name, siblings)` 在 `fix` 之后再避开 R7，`fold(name)` 是 R7 的比较键。
- TypeScript：buckyos-websdk 的 `src/portable_name.ts`，函数同名（`is_portable` 写作 `isPortable`）。
- 两边跑同一份测试向量：`src/kernel/buckyos-api/tests/portable_name_vectors.json`，websdk 的 `tests/portable_name_vectors.json` 是它的拷贝，两份内容必须一致；改规则时两边一起改。

## 系统服务视角(kernel/frame service)

服务通常需要通过buckyos-base的API把逻辑path映射到本机path(host-node-path)
服务不在docker里，所以可以直接通过目录转换访问本地目录，要切换到sdk上，方便后续对接cyfs 的fs api
用户通常不会手工管理服务，但系统有考虑面向单个服务提供“重新安装按钮“，用于修复一些问题


### 服务常用的目录

业务数据进 RDB 与桶（见上节），下面的目录只剩临时数据与可重建的 cache；新服务不得在这些目录下自建 `objects/`、`chunks/` 之类的内容寻址存储，
也不按路径打开 SQLite（经 `rdb_mgr`），RPC 与 RDB 里不保存本机路径。

/config/services/$service_name/* :服务保存配置的在system_config
$buckyos_service_data => cyfs://$zone_id/var/$service_name/ => $buckyos_root/data/var/$service_name : 服务有读写权限,系统卸载的时候会删除
$buckyos_service_cache => cyfs://$zone_id/cache/$service_name/ => $buckyos_root/data/cache/$service_name : 服务有读写权限,系统卸载的时候会删除
$buckyos_service_home => cyfs://$zone_id/srv/$service_name/=> $buckyos_root/data/srv/$service_name : 服务有读写权限,系统卸载的时候不会删除

服务也可以使用host-node-path,使用下面两个(通常不鼓励使用):

$buckyos_service_local_cache => /tmp/buckyos/$service_name
$buckyos_service_local_data => /opt/buckyos/local/$service_name

### RDB instance 数据分区

服务和 App 通过 `buckyos-api::rdb_mgr` 获取关系数据库连接串时，spec 中的 `partitions` 决定库的
物理目录和生命周期：

| 分区 | Kernel/Frame service | AppService | 备份、卸载与软重置语义 |
| --- | --- | --- | --- |
| `user_data`（默认） | `$buckyos_root/data/$appid` | `$buckyos_root/data/$user/$appid` | 属于用户/Zone 数据；保持既有 RDB 路径，不自动搬迁 |
| `local` | `$buckyos_root/local/$service_name` | 不允许 | 本机运行状态；不备份，随 `local/` 删除，缺失时自举空库 |
| `cache` | `$buckyos_root/data/cache/$service_name` | `$buckyos_root/data/cache/$user/$appid` | 可重建派生数据；不备份，卸载或软重置时删除 |
| `storage` | `$buckyos_root/storage/$appid` | 不允许 | 内核基础设施持久存储；不进入用户备份，不随普通卸载删除 |

`user_data` 为兼容已部署数据库，使用 `data/$appid`，不等同于上文
`$buckyos_service_data` 的 `data/var/$service_name`。RDB 的 `cache` 分区固定使用 `data/cache/**`，
不使用旧 runtime cache helper 的 `cache/**`。SQLite 文件必须位于所选分区的 base dir 内；
`../`、绝对路径覆盖和符号链接逃逸都会被拒绝。

## 内核服务视角

内核服务基本只和node-host-fs打交道
内核服务也可以使用buckyos_service_local_cache，buckyos_service_local_data

### 内核服务目录，这些目录通常只被内核服务访问,是System级别(Zone级别的)
$buckyos_root/data/srv/library/ => cyfs://$zone_id/srv/library/ : zone内共享的资料库
$buckyos_root/data/srv/publish/ => cyfs://$zone_id/srv/publish/ : zone级别的分享数据
$buckyos_root/storage : 内核基础设施在本机的持久化存储(dcfs chunks、named_store,未来可能包含dRDB数据),卸载不会删除
$buckyos_root/etc : 内核配置区,覆盖安装和卸载时的操作是逐个文件定义的
$buckyos_root/security : 启动配置、私钥和私有启动模板，不向应用容器默认开放


## 安装卸载整理

- 更新：二进制目录 $buckyos_root/bin/apps and service
- 更新时不删除： 默认都不删除
- 软重置: 通过control panel实现，这个是强业务逻辑
- 覆盖安装：覆盖安装的特点是 “如果不存在就复制“
  - 减少rootfs/bin/ 目录外的文件，这意味着应用本身还依赖"必须存在的外部数据" (rootfs是buckyos_root模版) 
- 卸载时不删除 
  - $buckyos_root/data/home/ (用户个人数据)
  - $buckyos_root/data/srv/ (服务持久数据 + zone共享数据)
  - $buckyos_root/storage (内核基础设施在各host-node上的持久化存储)
  - RDB `storage` 分区（位于上述 storage 目录）
  - 根据 $buckyos_root/bin/applist.json 决定保留哪些host-node-local-app的数据
- 卸载时删除
  - $buckyos_root/bin/ (二进制文件,删除前先读取applist.json)
  - $buckyos_root/data/var/ (服务运行数据)
  - $buckyos_root/data/cache/ (服务缓存数据)
  - $buckyos_root/local/ (服务本地数据)
  - RDB `cache` 和 `local` 分区；RDB `user_data` 按所在 data 子目录的既有规则处理
  - $buckyos_root/etc/ (系统配置,删除前自动执行身份备份)
  - $buckyos_root/logs/ (日志)
  - /tmp/buckyos/ (应用和服务的临时数据,在$buckyos_root外)

## 软重置
- 重新安装所有服务（更新二进制文件+重置服务）
  - 删除 $buckyos_service_data
  - 删除 $buckyos_service_cache
  - 保留 $buckyos_service_home
  - 删除 RDB `local`/`cache` 分区，保留 `user_data`/`storage` 分区；服务必须能从空库自举
- 删除所有应用和应用的数据
- 保留分布式系统的拓扑 （内核数据保留）
- 保留分布式存储（DFS+KV+RDB)
- 保留用户数据

执行细节：待定
