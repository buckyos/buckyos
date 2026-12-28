# 关键数据与备份恢复

本文写给负责 BuckyOS 服务器数据安全的管理员：Zone 里哪些数据是关键的，各自丢了会怎样；怎样用 `node_updater` 备份；怎样恢复到同一台机器，或者换一台机器、换一种宿主系统恢复。各目录的完整说明见 [路径与端口](paths-and-ports.md)。

## 关键数据

一个 Zone 的数据分三层：所有者的身份在所有者自己手里，节点的身份和 Zone 的配置在节点上，再往上是用户和服务的数据。

### 所有者的恢复密钥

所有者是激活时创建的第一个用户，恢复其身份所需的材料取决于激活方式。

- 网页激活时，私钥由所有者抄下的 12 个助记词生成，助记词就是它的备份。
- 命令行离线激活时，`buckyos provision activate --owner-key-backup` 在执行命令的机器上写出私钥文件。将目标设在节点运行时目录之外，激活后转移到所有者控制的离线介质。

节点的常规备份不包含这份单独保管的密钥。助记词或私钥文件丢失后，就无法恢复所有者身份，也无法完成需要所有者签名的操作，例如换版本类型恢复时重新签发设备文档。

### 节点上的关键数据

| 数据 | 位置（相对运行时目录） | 说明 |
| --- | --- | --- |
| 节点身份 | `etc/node_identity.json` | 有它节点才算已激活。没有它，节点会回到等待激活的状态 |
| 设备的 DID 文档和私钥 | `local/identity/<设备名>.<Zone 主机名>/`、`security/<设备名>.<Zone 主机名>/` | 设备私钥丢了，SN 和其它 Zone 不再承认这台设备 |
| 启动配置 | `security/start_config.json` | 含所有者文档、Zone 名、管理员密码的摘要、域名托管方式；节点首次启动时用它初始化 system-config |
| Zone 文档 | `etc/zone_document.jwt` 等 | Zone 的启动信息，由所有者签名 |
| system-config 数据库 | `local/system_config/` | Zone 的全部配置：用户、设备、服务与应用的配置、权限、verify-hub 的签名私钥。丢了等于 Zone 没了 |
| 服务和应用的数据库 | `data/<服务>/`、`data/<用户>/<应用>/`、`data/.fsdb/` | 消息、任务、工作区、文件权限和分享记录等 |
| 用户文件和 Agent 工作目录 | `data/home/<用户>/` | 用户自己的文件、应用数据、各 Agent 的工作目录 |
| Zone 共享数据 | `data/srv/library/`、`data/srv/publish/` | Zone 内共享的资料库和对外公开的内容 |
| 对象存储 | `storage/` | NamedStore 里的对象和文件块，很多服务的数据本体在这里 |
| DNS 服务商 token | `security/dns_credentials/` | 可以到服务商后台重新申请一个 |
| Zone 域名证书 | `local/identity/<域名>/`、`local/identity/_.<域名>/`，私钥在 `security/` 的同名目录 | 自动签发的证书丢了，系统会重新签发；上传的证书（`server.meta.json` 里 `renewal.manager` 是 `manual`）系统补不回来，要向 CA 重新下载或重签 |

不是关键数据、丢了可以重建的有：程序文件（`bin/`，`applist.json` 除外）、`libexec/`、扩展工具 `tools/`、日志 `logs/`、缓存 `data/cache/`、临时文件，以及每个应用实例的 Docker 命名卷和容器镜像。

## 备份工具：node_updater

整机的备份和恢复由 `node_updater` 完成，它在 `/opt/buckyos/bin/node-updater/node_updater`。要用 root 运行，因为它要读写整个运行时目录。BuckyOS Desktop 用户在 BuckyOS App 的“备份与恢复”里做同样的事，App 调用的也是它。

| 子命令 | 作用 |
| --- | --- |
| `status` | 节点的状态：是否激活、所有者、是否在运行、有没有没做完的操作 |
| `export` | 把节点的数据导出到一个新的备份目录 |
| `inspect` | 检查一份备份是否完整，以及这台节点能不能恢复它 |
| `import` | 把备份恢复到一台空节点上 |
| `reset` | 把节点恢复到刚安装、未激活的状态 |
| `verify` | 恢复后逐个访问备份里记录的对外地址，确认它们还能用 |

每个子命令都把结果写成 JSON，路径由 `--result` 指定。结果里的 `status` 说明成功或被拒绝的原因，例如 `not_stopped`（服务还在运行）、`not_empty`（目标节点不是空的）、`no_space`（目标空间不够）。

```bash
sudo /opt/buckyos/bin/node-updater/node_updater status --root /opt/buckyos --result /root/status.json
```

### 几个设计取舍

- 导出时要停止服务。数据库和对象存储在运行时一直在写，停下来复制才能保证一致。导出期间 Zone 无法访问。复制完成后，工具会确认这段时间里服务没有被启动、数据没有被改动；否则删掉这次写出的内容，返回 `source_changed`。
- 备份不加密，是一个普通的文件夹。里面有设备私钥、DNS token、证书私钥和全部数据，保管时要像保管一块硬盘一样对待。可以用自己的工具继续处理，比如压缩、加密，或同步到 NAS。
- 备份与宿主系统无关。文件按运行时目录的相对路径存放，可以在 Linux、Windows、macOS 之间恢复。为此导出前会检查文件名，有某个宿主系统放不下的名字（例如含有 `:`）时拒绝导出（`unportable_names`），结果里列出这些名字；改名后再导出，或者加 `--no-validate` 跳过检查，代价是这份备份在部分系统上恢复不了。
- 只支持只有一个 OOD 的 Zone。Zone 文档里不止一个 OOD 时，导出返回 `unsupported_topology`。

## 备份

```bash
sudo /opt/buckyos/bin/node-updater/node_updater export \
  --root /opt/buckyos --dest /backup --stop \
  --result /root/export-result.json
```

- `--dest` 必须是已有的目录，而且不能在运行时目录里面。
- `--stop` 表示服务在运行时先停下，导出完再启动；不加它而服务在运行，导出会被拒绝。加 `--leave-stopped` 导出完不再启动，换机器迁移时用。
- `--dry-run` 只扫描：估算大小、检查目标空间和文件名，不停服务、不复制。

导出结果是 `/backup/BuckyOS-Backup-<Zone 主机名>-<UTC 时间>/`，里面有：

- `backup.json`：清单。只有 `state` 为 `complete` 的才是完整的备份。
- `index/files.jsonl`：每个文件的路径和摘要。
- `payload/`：按运行时目录相对路径存放的数据。
- `verify/checklist.json`：对外发布过的地址，恢复后验收用。

备份包含 `data/`、`storage/`、`local/`、`etc/`、`security/` 和 `bin/applist.json`，但不包含其中的程序文件、属于这台机器的文件（如 `etc/machine.json`、`etc/product.json`）和缓存。`storage/named_store.json` 指到运行时目录以外的存储位置也会导出，在备份里放在 `storage/<存储 ID>/` 下，恢复后就在新机器的 `storage/` 里。应用的程序包、容器镜像、依赖缓存都不在备份里，恢复后由系统重新准备，需要联网下载。

目标空间要比数据量多留 5%，至少多留 64 MB；目标是 FAT32 而有 4 GB 以上的文件时会拒绝。备份目录和文件的属主是执行 `sudo` 的那个用户，权限是 0700 和 0600。

> **规划：** 定时备份、增量备份、备份到 Zone 或云端都还没有实现。现在每次导出都是一份完整的副本，并且要停止服务。多 OOD Zone 的备份与恢复属于企业版集群能力的一部分，同样在规划中。

## 恢复

恢复只能写入空节点：刚安装、没有激活、没有数据的节点。已激活或有数据的节点会被拒绝（`not_empty`），要先用 `reset` 清空。

### 恢复到另一台机器

1. 在新服务器上安装 BuckyOS，不要激活。网络配置 `etc/machine.json` 要和原来相同（见 [企业部署指南](deploy.md)）；备份来自 `buckyos.ai` 而新节点接入 `buckyos.io`（或反过来）时，会返回 `environment_mismatch`。
2. 把备份目录复制到新服务器。
3. 检查备份。加 `--deep` 会逐个核对每个文件的摘要：

   ```bash
   sudo /opt/buckyos/bin/node-updater/node_updater inspect \
     --backup /backup/BuckyOS-Backup-<...> --root /opt/buckyos --deep \
     --result /root/inspect-result.json
   ```

4. 导入：

   ```bash
   sudo /opt/buckyos/bin/node-updater/node_updater import \
     --root /opt/buckyos --backup /backup/BuckyOS-Backup-<...> \
     --skip-owner-check --stop --start-after --mode interactive \
     --result /root/import-result.json
   ```

5. 启动后验收：

   ```bash
   sudo /opt/buckyos/bin/node-updater/node_updater verify \
     --backup /backup/BuckyOS-Backup-<...> --via local \
     --result /root/verify-result.json
   ```

如果 `inspect` 结果中 `service-settings` 的 `action` 是 `convert`，说明导入时会迁移旧版工作区设置。工作区 v1 的普通文件上限若为旧默认值 32 MiB，迁移到 v2 后会更新为 16 GiB。其他上限和设置保持原值。

导入时先写数据，最后写身份；中途失败会回到空节点，可以直接重做。`--stop` 先停掉刚安装的服务，`--start-after` 导入后启动。`--mode` 必须写，`interactive` 在需要时询问，`silent` 不询问。

关于所有者确认：导入需要一份所有者签名的恢复证明（`--owner-proof`），证明这次恢复得到了所有者同意。BuckyOS App 恢复时会自动生成它，有效期 10 分钟。在服务器上用命令行恢复时，操作者已经拥有 root 权限，可以用 `--skip-owner-check` 跳过。

版本类型不同时（例如把 Desktop 的 Lite 版备份恢复到 Linux 的完整版上），`inspect` 会给出一份需要所有者重新签名的设备文档，用 `--device-doc` 交给 `import`。用 `--skip-owner-check` 又不提供它时，导入照常完成，但会警告部分应用可能无法安排运行。

`verify --via local` 在本机访问备份里记录的地址：文件分享、Public 内容、`/ndn/` 对象、HomeStation、AiWorkspace 的对外地址。外网的访问路径（SN 或 DNS）切换到新机器后，再用 `--via public` 从公网验收一遍。Zone 用的是私有 CA 签发的证书时，加 `--ca <根证书 PEM>`。`--wait-secs` 设置最多等待服务就绪的秒数，默认 300。

新机器的公网地址和原来不同时，检查域名的 A/AAAA 记录是否已经指向新地址。恢复到新机器后，不要再启动旧机器上的同一个节点：同一个节点身份不能同时在两台机器上运行。

### 换宿主系统时的差异

在 Linux、Windows、macOS 之间恢复时，工具会转换路径写法。有几项不会完全保留：

- Agent 在宿主机上使用的 Linux 账号（`etc/host_account.json`）只在新机器也是 Linux、且有这个账号时才恢复，否则要重新设置。
- Agent 工作区里与宿主系统有关的内容需要重建。
- 应用实例卷和 Agent 的缓存不在备份里，例如 Agent 浏览器的登录状态会丢失。

### 在同一台机器上回到某份备份

先重置，再导入：

```bash
sudo /opt/buckyos/bin/node-updater/node_updater reset \
  --root /opt/buckyos --stop --mode interactive \
  --result /root/reset-result.json
```

`reset` 删除数据区（`data/`、`storage/`、`local/`、`etc/` 和 `security/` 里属于 Zone 的内容），保留程序文件和属于这台机器的文件，节点回到未激活状态。删除之前，它先把身份文件（节点身份、Zone 文档、设备和证书的私钥、DNS token 等）备份到 `--identity-backup` 指定的目录，不指定时放在执行 `sudo` 的用户主目录下的 `buckyos_backup/`，目录名形如 `BuckyOS-Identity-<Zone 主机名>-<UTC 时间>`。`--mode silent` 时要加 `--yes` 确认；加 `--start-after` 重置后启动服务，节点进入等待激活的状态。

重置之后用上面的 `import` 恢复。`reset` 也是让一台节点重新激活成另一个 Zone 的办法：身份文件都在运行时目录里，只删除程序文件不会让节点回到未激活状态。

## 对应实现

- `src/kernel/node_updater/src/main.rs`：命令行入口和各子命令的参数
- `src/kernel/node_updater/src/backup/scope.rs`：备份包含、排除的路径，`reset` 的删除范围和身份备份的范围
- `src/kernel/node_updater/src/backup/export.rs`：导出、单 OOD 检查、空间检查、运行时目录以外的 NamedStore、备份目录命名
- `src/kernel/node_updater/src/backup/inspect.rs`：备份检查、网络是否一致
- `src/kernel/node_updater/src/backup/import.rs`：导入、空节点检查、所有者恢复证明
- `src/kernel/node_updater/src/backup/convert.rs`：跨宿主系统恢复时的转换
- `src/kernel/node_updater/src/backup/reset.rs`：重置和重置前的身份备份
- `src/kernel/node_updater/src/backup/verify.rs`：恢复后的地址验收
- `src/kernel/node_updater/src/backup/live.rs`：判断服务是否在运行，停止和启动服务
- `src/kernel/node_updater/src/backup/device_doc.rs`：换版本类型时重签的设备文档
- `buckyos-node-control`（[buckyos-client-libs](https://github.com/buckyos/buckyos-client-libs) 的 `crates/node-control`）：Linux 上通过 systemd 停止、启动 `buckyos.service`
- `src/kernel/buckyos-api/src/backup_checklist.rs`：验收清单的共享类型；各服务的清单在 `src/frame/nfs_server/src/backup_checklist.rs`、`src/frame/homestation/src/backup_checklist.rs`、`src/frame/aiworkspace/store/src/backup_checklist.rs`
- `src/kernel/buckyos-api/src/portable_name.rs`：跨宿主系统的文件名规则

## 深入阅读

以下是中文的内部设计文档，可能滞后于实现，以代码为准。

- [系统里的关键数据](<../../../design/key data.md>)
- [BuckyOS 里的 Path](../../../design/path_usage.md)
