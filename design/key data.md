# 系统里的关键数据(理解备份与恢复)

/config/ 保存在SystemConfig里的KV数据（结构化的)，读多写少
cyfs:// 保存在系统分布式文件系统的（非结构化）数据，系统会尽力维护数据的可靠性和可用性。单机版(桌面版)会直接映射到 $buckyos_root/data/ 下

> /config/ 统一变成 /config/原路径（只读,写入需要通过SDK API）
> cyfs:// 映射到标准的linux路径风格
> 系统内部的路径都是linux风格的，windows的路径用wsl风格 /mnt/c/xxx 但我们不鼓励使用
> 应用层来说，他们看到的是一个sandbox中的文件系统，看不到Node Host的文件系统。在这个sandbox文件系统中，所有文件夹的结构是固定（不会受到buckyos desktop版本安装目录选择的干扰）
> 用户存储配额由res_pool管理
> 详细的路径映射规范见 path_usage.md

## 基本术语

1. Info: 保存上报的信息,除了了上报方,对其他人只读
    DeviceInfo, (NodeInfo) 目前没有区分DeviceInfo和NodeInfo,所以暂时没有NodeInfo 

2. Settings:允许用户调整的功能配置,调度器(系统)不会自动修改
        AppSettings
        ServerSettings
        UserSettings
        SystemSettings
3. Config:调度器(系统)自动构建的运行配置,不允许用户手动修改
        AppConfig, ServerConfig，根据ServiceInstance实时刷新的权重信息
        NodeConfig, 调度器产生的，运行在指定设备上的 实例配置，包含AppInstanceCopnfig和KernelServiceInstanceConfig
            - AppInstanceConfig
            - KernelServiceInstanceConfig
            - ServiceInstanceConfig

4. Doc:对系统来说只读的一些可验证的配置,通常有明确的签发人
    保存在doc中的内容不能修改 ,修改需要走重发布流程
    UserDoc，创建用户时导入/创建
    DeviceDoc，设备加入集群时创建，一般以JWT的形式存在，需要Zone Owner的有效签名
    AppDoc 由发行者创建（由于量太大，已知的AppDoc一般是通过Repo的meta-index-db管理，已经安装的AppDoc会嵌入到AppConfig中
    ServiceDoc 由发行者创建
    AgentDoc，由发行者构建

## 权限控制

系统权限控制的基本4元组是(userid,appid,action,target_res_path)
"用户使用应用想目标资源发起了动作）
权限模式取`交集`模式，当userid和appid同时拥有权限时，权限判定才能成功。

RBAC权限管理基本只对服务生效，本地文件系统走传统的基于文件系统的权限控制。我们目前只区分：

- 不运行在docker里的进程：原则上有所有权限，通过开发规范控制自己的访问
- 运行在docker里的进程：能访问的目录严格受到docker磁盘挂载逻辑的限制

### 内部用户权限

按权限由高到低:

- limit_user 受限用户 （目前未支持)
- user 普通用户(userid):普通用户，能读所有用户数据，可写用户的非敏感数据
- sudo_user:普通用户的管理模式，可以修改用户的所有数据
- admin 管理员用户，可以读取系统的所有数据，写系统的非敏感数据
- root: zone-owner，sudo admin ,可以读写系统的所有数据。

### 外部用户权限

考虑到外部用户关系的应用相关复杂性，目前系统只区分3个级别
我们希望这些权限可以由应用来自行管理。

- guest 匿名外部用户
- contact 已知信息的联系人
- friendOf(user_id) 系统内某个用户的好友

### 如何正确的处理sudo?

普通用户的sudo主要是防止用户误操作自己的敏感数据

- 比如安装应用不需要sudo,但是删除应用需要sudo(因为会导致数据丢失)
- sudo权限的获取? 类似Linux UAC，用户需要再登陆一次。
管理员用户的sudo主要是在对系统进行关键修改时需要
为了保护root私钥，root权限很少使用,使用时必须使用秘钥(目前系统里只有修改zoo_config是需要root权限的),使用Root权限的场合通常都要签名. 系统永远不保存root的私钥,因此系统不可能自动化的执行任何root权限操作

### 各种服务权限（由高到底）

kernel:内核服务，未指定appid视在内核态工作,可以读写系统的所有数据
services:系统服务，
app:应用服务,用用户绑定
fun_instance:用户安装的,只在工作流中存在的扩展应用,比如为照片处理增加一种算法.这类应用不会常驻后台,按需拉起

## 系统数据

/config/boot/config 系统ZoneConfig,该配置是所有人可读的
/config/security/verify-hub/key
系统启动时构造的verify-hub私钥，公钥在boot/config里

/config/system/domain_hosting
自有域名的托管方式和证书来源（`DomainHosting`：必填 `schema_version` = 1，`mode` = sn | manual | dns_api，`certificate` = acme | upload，`domain`，dns_api 时还有 `provider` 和 `credential_id`，可选 `acme_issuer`）。激活时写在 `start_config.json` 的 `domain_hosting`，scheduler 首次启动时写入 system-config，之后由 node_daemon 更新（Desktop 设置的 Zone 页）。默认域名没有这个 key。不含 token 和私钥。

### 节点本机的域名凭据与证书（不进 system-config）

`$BUCKYOS_ROOT/security/dns_credentials/<credential_id>.json`
DNS 服务商的 token，必填 `schema` = `buckyos.dns_credential.v1`，root 属主、0600（目录 0700）。只有 dns_api 托管才有，用于 ACME DNS-01、写记录和修复记录。网关配置只引用路径。不进 `start_config.json`、system-config 和日志。丢了可以到服务商后台重新申请。

`$BUCKYOS_ROOT/local/identity/<域名>/`、`$BUCKYOS_ROOT/local/identity/_.<域名>/`
`<域名>` 和 `*.<域名>` 的证书 `server.fullchain.pem` 与 `server.meta.json`；私钥 `server.private.pem` 在 `$BUCKYOS_ROOT/security/` 的同名目录（0600）。`server.meta.json` 的 `renewal.manager`：`acme` 由系统续期，丢了可以重新签发；`manual` 是用户上传的，系统不续期、不替换，丢了要向 CA 重新下载或重签，备份要包含它。

备份脚本 `etc/backup.py` 包含上面两类文件。整机的备份与恢复用 `node_updater export / inspect / import / reset`（BuckyOS APP 的“备份与恢复”调用的就是它们），格式和范围见 [Node Updater 设计](../product/buckyos_desktop_installer/Node%20Updater%20设计.md) 第 8 节；`reset` 之前自动生成的 `identity` 级备份覆盖 `etc/backup.py` 管的这些身份文件，格式与整机备份相同。`etc/backup.py` 仍可单独使用，两者互不依赖。

/config/system/rbac/policy 系统RBAC动态策略尾部，由调度器根据系统当前用户、节点、服务生成；完整RBAC配置由API runtime用内置默认配置与该尾部合成

cyfs://$zone_id/srv/library/ 
zone级别的库数据,对zone外不可见,zone内默认所有用户都有读写权限,但是只对自己创建的文件有删除权限。映射到 $buckyos_root/data/srv/library/

### NDN数据

从规划上来说,我们的目标DCFS的底层就是NDN，其数据存储底层是一致的，只是用不同的结构来展示。
- DFS，传统的树结构访问
- NDN，提供面向未来的图结构访问，并能与cyfs://的ndn访问直接兼容

目前，需要能被cyfs://协议访问的数据需要放入named_mgr, named_mgr需要占用独立的存储空间。
get_buckyos_named_data_dir(mgr_id: &str) 
$buckyos_root/storage/ndn/$mgr_id/ --> cyfs://ndn/$mgr_id/ 

## KernelService相关数据

目前暂时不区分KernelService和FrameService. 

#### 配置数据

/config/services/$servic_id/config 服务的运行状态,由调度器构造，包含了高效访问该服务的关键信息
/config/services/$servic_id/settings 服务自己的配置,一般由服务自己的面板配置。

#### 服务数据

get_buckyos_service_data_dir($service_name) --> $buckyos_root/data/var/$service_name --> cyfs://$zone_id/var/$service_name/
服务有读写权限,系统卸载的时候会删除

#### 服务持久数据

get_buckyos_service_home_dir($service_name) --> $buckyos_root/data/srv/$service_name --> cyfs://$zone_id/srv/$service_name/
服务有读写权限,系统卸载的时候不会删除

#### 缓存数据

重要缓存是非用户创建的，对应用完整性有显著帮助的数据。在空间足够的情况下，系统会尽量保存这类数据。比如对一个社交服务来说，其它用户的头像都应该保存在Cache中。

get_buckyos_service_cache_dir($service_name) --> $buckyos_root/data/cache/$service_name --> cyfs://$zone_id/cache/$service_name/
服务有读写权限,系统卸载的时候会删除

#### host-node-path(通常不鼓励使用)

get_buckyos_service_local_data_dir($service_name) --> /opt/buckyos/local/$service_name
该目录不会映射到cyfs上,面向高级开发者提供高性能本地存储选项

get_buckyos_service_local_cache_dir($service_name) --> /tmp/buckyos/$service_name
本地缓存数据等价于传统的/tmp数据，用来保存计算的中间结果。系统会定时清理本地缓存数据


## 用户数据

用户数据分两类：

- 用户个人数据：保存在 cyfs://$zone_id/home/$userid/ 下，包括个人文件、应用数据等
- 用户配置数据：保存在 /config/users/$userid/ 下，包括用户设置和应用设置

> 应用可以申请访问用户个人数据中的特定目录（如 home/$userid/Photos）
> zone级共享数据（如 srv/library/）不属于用户数据，由zone级备份覆盖

站在用户的角度,只需要备份下面两个目录下的数据就足够了
/config/users/$userid/ 用户的系统配置数据
cyfs://$zone_id/home/$userid/  用户的全部个人数据

`用户数据不是和Zone绑定`的,可以通过导出+导入的方法将用户数据迁移到另一个Zone.

### 配置数据

/config/users/$userid/settings 需要sudo才能写
/config/users/$userid/profile 用户私有 Profile，普通用户可自行读写
/config/users/$userid/apps/$appid/settings 普通权限即可读写

### 个人数据（传统的home文件夹)

cyfs://$zone_id/home/$userid/ -> $buckyos_root/data/home/$userid/
用户的全部私有个人数据,可以授权部分文件夹给指定应用访问

## 应用数据

cyfs://$zone_id/home/$userid/.local/share/$appid/ -> $buckyos_root/data/home/$userid/.local/share/$appid/
app有读写权限的永久数据区,谨慎写入。默认在app卸载时删除,用户可选保留

### 应用临时数据
/tmp/buckyos/$appid


## 访客(好友)数据和权限

默认可以访问Zone通过NDN公开的数据


## 设备数据

### /config/devices/$device_id/info 

设备的实时状态信息,由node_daemon汇报,对访问来说最重要的信息就是实时ip地址信息
device得到自己的ip地址信息并不是一个简单的事情

### /config/devices/$device_id/doc 

设备的DID Docment(JWT),由集群的Owner添加设备时写入。所有人都可读


## node相关

/config/nodes/$device_id/config 节点的运行配置信息,由调度器构建
/config/nodes/$device_id/gateway_config 节点的网关配置,由调度器构建


## 保留的name

name要放在域名里，因此首先要是一个合法的域名（注意不能包含下划线和.)

保留的名字:
owner,root,admin,user,device,ood,kernel,service,services,app,guest,
node-daemon,scheduler,system-config,verify-hub,repo-service,control-panel,
library,publish,home,cache,var,storage,local,tmp,logs
应用名必须是 `发行商-应用名` 形式,发行商名字中不能包含-


## 应用容器内文件系统视图

- BUCKYOS_ROOT基本固定到/opt/buckyos ，所以app总是可以在  /opt/buckyos/bin/$APP_ID 目录下看到自己的PKG_DIR(有读写权限)
    - 原始目录不可写，在 /mnt/buckyos/pkg, 初始化私有卷时复制过去（这是一个固定的启动脚本）
- 每个 App/Agent 都有一个自己的 Instance Volume,容器内挂载到 /opt/buckyos/instance,读写+可执行,不属于 user_data
  - 典型用途: PKG_DIR 工作副本、运行时依赖缓存、App 私有可执行视图、Agent session-bin
  - 该卷随 app instance 生命周期管理,不映射到 cyfs://home,也不作为用户个人数据备份入口
- BuckyOS ExtTools 作为节点共享卷只读+可执行挂载到 /opt/buckyos/tools
  - App/Agent 不允许写 /opt/buckyos/tools
  - 系统工具入口约定为 /opt/buckyos/tools/store
- /opt/buckyos/instance/tools/bin 每 App 一份,由 AppService 启动时根据
  该 App 的 tool 授权清单渲染 symlink 到 /opt/buckyos/tools/store,挂载为可读+可执行
  (App 内部可重建,修改通过控制平面的授权变更触发重新渲染)
- ExtTools 卷里可能会包含固化好的deno-cache和uv-cache,减少磁盘占用
  - lowerdir: /opt/buckyos/tools/deno-cache (ExtTools 卷,全局只读)
  - upperdir: /opt/buckyos/instance/cache/deno (App 私有,记录本 App 新增的依赖)
  - merged:   $DENO_DIR (容器内 deno 实际使用的路径)
  - UV也使用同样的模式  /opt/buckyos/tools/uv-cache
- 根据用户的授权，选择性挂载 （buckyos filebrowser相同视图)
  - 在 /home/$userid/ 目录下看到授权后的 buckyos 用户数据
  - 在 /opt/buckyos/storage/ 目录下看到named store的原始数据（
  - 在 /mnt/$nodeid/ 目录下，看到非buckyos体系下的用户数据（用户设备上的数据)，此时已经开始走cyfs体系
    - /mnt/self/ 可以看到当前zone的cyfs根目录
    - /mnt/$zoneid/ 可以看到别的zone的cyfs目录
    

## Agent容器内文件系统视图 （分离数据和可执行文件)
- Agent RootFS 在 app_data 目录下,容器内为 /home/$userid/.local/share/$agentid,host 上对应 $BUCKYOS_ROOT/data/home/$userid/.local/share/$agentid.通常是session data和交付记录.读写权限,不作为可执行层使用
- Agent 的 session-bin 属于 Agent 所在 App 的 Instance Volume
  渲染到 /opt/buckyos/instance/tools/$agent_id/$session_id/, 里面都是符号链接或 tombstone。有读写权限,可执行
- Agent通过工具 exec_on("nodeid",cmdline) 在任意zone内设备上运行命令（或则是标准的ssh命令，还可以解决文件传输的问题)



## 通用约定
- BUCKYOS_ROOT=/opt/buckyos (固定)
- 环境变量契约:BUCKYOS_APP_ID, BUCKYOS_DATA_DIR, BUCKYOS_INSTANCE_VOLUME, BUCKYOS_EXTTOOL_DIR, ...
- /tmp: tmpfs, 1GB, 容器销毁清空


## App 容器视图

### 代码层 (只读为主)
- /opt/buckyos/bin/$APP_ID/      # PKG_DIR, 建议视为只读,ScriptHost目录为可读写
  source: /mnt/buckyos/pkg (只读挂载)
  init: 首次启动 copy-on-init

### Instance 层
- /opt/buckyos/instance/         # 每 App 私有 Docker volume,读写+可执行,非 user_data
- /opt/buckyos/instance/cache/   # 本 App 运行时依赖缓存 upper
- /opt/buckyos/instance/tools/   # 本 App 可写可执行工具视图

### 工具层
- /opt/buckyos/tools/store/      # ExtTool 全局只读,所有 App 共享
- /opt/buckyos/instance/tools/bin/ # 按本 App 授权渲染的 symlink,由 App 私有卷承载
- /opt/buckyos/tools/deno-cache/ # OverlayFS lower
- /opt/buckyos/tools/uv-cache/   # OverlayFS lower

### 数据层
- /home/$userid/.local/share/$appid/                              # 本 App 结构化数据,noexec
  source: $BUCKYOS_ROOT/data/home/$userid/.local/share/$appid/
- /mnt/self/                     # 当前 zone CYFS 根, noexec
- /mnt/$zone_id/                 # 其他 zone CYFS 视图(按授权)
- /mnt/$node_id/                 # 特定设备的host fs数据(按授权)

## Agent 容器视图
(继承 App 视图,增加 session 层)

### Agent 工具层(扩展)
- /opt/buckyos/instance/tools/$agentid/$sessionid/    # session-bin, 读写可执行


### Agent Root (数据层，和App语义不同)
- /home/$userid/.local/share/$agentid/
  source: $BUCKYOS_ROOT/data/home/$userid/.local/share/$agentid/
  ├── sessions/$SESSION_ID/      # ssession 交付物
  ├── memory/                    # 跨 session 记忆
  └── skills/                    # 通用技能


## 权限矩阵
| 卷                      | 读 | 写 | 执行 |
|-------------------------|----|----|------|
| PKG_DIR                 | ✓  | ✓  | ✓    |
| ExtTool tools/store     | ✓  | ✗  | ✓    |
| instance/               | ✓  | ✓  | ✓    |
| instance/tools/bin (App)| ✓  | ✓  | ✓    |
| instance/tools/$agentid/$sessionid(Agent) | ✓ | ✓ | ✓ |
| app data/               | ✓  | ✓  | ✗    |
| /mnt/<zone>             | ✓  | ✓* | ✗    |
