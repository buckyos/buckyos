# klog 隔离磁盘故障与跨机演练

## 已实现：有界 ext4 ENOSPC

入口是 `src/kernel/klog_daemon/tools/run_storage_faults.py`。Python 只用标准库，复用统一验证入口和现有三节点夹具，不依赖已安装的 BuckyOS，也不读写 `/opt/buckyos`。

从仓库根目录以普通用户运行：

```bash
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_storage_faults.py
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6 uv run --no-project --offline python src/kernel/klog_daemon/tools/run_storage_faults.py --run
```

第一条只检查 Linux、工具、至少 2 GiB 可用空间和实际创建私有 mount/network/PID namespace 的权限。需要 sudo、unshare、mount、umount、mkfs.ext4、losetup、ip、findmnt、timeout；sudo 必须非交互可用。缺少条件返回 `not_run`、退出码 2。不会安装工具或调整系统权限。构建依赖须提前缓存；专用入口的构建上限为 120 秒，适合已准备好的测试机。

第二条显式运行故障。入口只在 `src/target/klog-validation/` 下创建新的私有目录，预分配固定 128 MiB 普通镜像文件。仅隔离 worker 通过 sudo 创建命名空间、格式化镜像并挂载 ext4；mount propagation 为 private，网络中只启用 lo。检查镜像大小/属主、三个命名空间、真实挂载点、设备号和文件系统大小后才把挂载证明交给测试。daemon、Cargo 和验证 runner 降回原普通用户运行。不会接受任意块设备或已有输出目录。

测试依次执行：

1. 启动三个已认证 voter，停下一个 Follower，将其完整静止数据复制到测试盘，并以原身份重启、追平。
2. 固定块写入并同步 filler，最多写 128 MiB，必须取得实际 `ENOSPC`。
3. 持续向健康 Leader 写入，要求故障 Follower 的日志同时证明真实 `No space left on device` 和 Raft Fatal，且进程非零退出；写入次数和等待时间都有上限。
4. Follower 退出后，多数派再成功接受 8 条写入。
5. 删除 filler，重启原 Follower；遍历全部分页，将每个副本的 ID/内容与客户端全部成功写入逐项比较。校验身份文件未变、readiness 恢复，并向 Leader 重试原 request ID、验证集群去重结果不变。

结果记录 `KLOG_STORAGE_FAULT_RESULT`，包含实际填充字节、错误、退出码、核对条目数等。去重检查针对当前集群 Leader，不声称单独验证了故障 Follower 晋升后的去重状态。此次场景主要覆盖 Raft WAL 的实际写满错误；不覆盖 Leader 盘满、状态库单独写满、快照 build/install 写满、EIO、只读文件系统、硬件断电或控制器缓存故障。

## 判定、清理与运行边界

`storage-enospc` 在 `validation.toml` 中标记 `manual=true`，不被 `--suite all` 自动执行。Rust 用例标记 ignored；普通 Cargo 明确显示 ignored。统一入口在显式选择该场景时执行 ignored 用例，但没有有效挂载证明会返回 `not_run`，不能报告通过。证明文件是开发夹具的误操作保护，不是针对有权限修改测试代码的用户的安全隔离机制。

worker 有 360 秒总上限，超限再等 10 秒终止；每个 Rust 用例 180 秒。PID namespace 与统一入口负责清理所属子进程。worker 卸载后，外层再只读检查镜像没有 loop 关联。只有用例通过、worker 正常结束、挂载已卸载、loop 已释放，最终才算通过并删除镜像。失败或未执行保留镜像、日志和结果；不要直接公开包含临时凭据的失败目录。

命名空间正常销毁可清理本轮挂载。宿主机掉电、强制终止外层入口或内核异常仍可能留下没有最终判定的目录，必须检查挂载/loop 和存活进程后再清理；不把只有中间报告的场景当作通过。镜像硬上限只约束故障卷，健康节点的数据库和构建产物仍在普通文件系统；测试不是全进程磁盘配额。

生产恢复不能从这次自动化夹具推导为无人干预：空间不足时保留原数据并退出，空间修复后可由外部 supervisor 重启、自动追赶。当前 klog 尚未接入系统 supervisor；释放空间、修复介质和决定是否替换节点仍属于运维控制面。永久丢失 quorum 时不能自动重新 bootstrap，见 [恢复运维](recovery.md)。

## 跨 VM / 跨物理机方案（待执行）

第一阶段建议三个独立 Linux VM，每台 2 vCPU、2 GiB RAM、16 GiB 系统盘和 8 GiB 可丢弃数据盘。测试二进制预先构建，不在小 VM 内编译 workspace。三个 VM 总计 6 GiB RAM、72 GiB 虚拟磁盘，不直接复用正在运行完整 BuckyOS 的节点。

同一 PVE 宿主上的 VM 只有独立 OS/进程/虚拟磁盘，底层物理机与存储仍共享。可验证跨 VM 链路和 VM 重启，不能声称通过了物理宿主掉电、独立存储介质或机房故障验收。后一层需要三个独立物理故障域，并重跑相同场景。

当前 peer 使用 HTTP，请求签名不认证响应。实验先用双向认证的 SSH 隧道保护整个 TCP 链路，保留 daemon 四类监听和 admin 的 loopback 限制。每个节点分配全局唯一的 Raft/inter-node/admin/rpc 端口；本机监听自己的端口，通过指向其余节点的本地转发提供其他节点的端口，所有节点看到一致的 loopback 端点映射。节点间每个方向独立建立隧道，严格验证主机密钥，使用专用实验凭据和转发白名单，不转发 SSH agent。管理器另建 admin/rpc 隧道采集结果。未完成端点映射、所有方向连通性和身份验证前，不启动 Raft。

网络故障仅针对实验隧道的专用端口/地址或客体内专用网络，管理 SSH 保持独立可达。不得在 PVE 的 vmbr0 或现有 VM 的共享网卡直接施加全局丢包、停网或填盘。SSH 的重连、keepalive 和 TCP 队头阻塞影响恢复时间，必须记录；这套结果也不代表未来原生安全传输的性能。

| 顺序 | 场景 | 必须留证的判定 |
| --- | --- | --- |
| 1 | 环境与三 voter 基线 | 二进制摘要一致、时钟偏差满足认证窗口、唯一 bootstrap、独立身份/数据盘、全方向隧道、readiness；从零部署并全量比对内容 |
| 2 | 单 Follower 进程退出 / VM 重启 | quorum 写入持续成功，原身份恢复，全部确认数据和幂等重试一致 |
| 3 | Leader 退出 / VM 重启 | 新 Leader 形成，失败与未知结果分开，原 request ID 重试收敛，全副本历史一致 |
| 4 | 对称 / 非对称分区、延迟、丢包 | 少数派不能确认新写，恢复后自动收敛；故障确实作用于指定方向且不影响管理通路 |
| 5 | 隔离数据卷 ENOSPC、只读、EIO | 错误传播与健康状态正确，多数派行为明确；修复后原身份恢复或按显式成员替换计划处理 |
| 6 | 大状态 purge 后快照追赶与中断 | 分批历史校验、快照预算和峰值空间、恢复时间、业务写延迟；不以 max ID 一致替代完整内容核对 |

客户端日志应保存每次请求的 ID、主体、内容摘要、开始/结束时间和成功/失败/结果未知分类；未知结果只用原 ID 重试，不当作已失败而另造业务写。每例保存节点配置、版本、身份摘要、日志、隧道与故障注入证据。尚未实现远程编排和完整跨机历史检查器；`multi-ood` 在统一清单中继续保持 planned/not_run。完整 BuckyOS 多 OOD 还需要系统身份/配置供应、托管和消费者接入，不能用独立 daemon 的 VM 演练代替。

## 对应实现

- `src/kernel/klog_daemon/tools/run_storage_faults.py`
- `src/kernel/klog_daemon/tools/tests/test_storage_faults.py`
- `src/kernel/klog_daemon/tests/storage_faults.rs`
- `src/kernel/klog_daemon/tools/run_validation.py`
- `src/kernel/klog_daemon/validation.toml`
