# klog 快照暂存空间与阻塞 IO

## 范围与不变量

本轮治理运行时调度与可丢弃的快照暂存文件，不改变格式 4 的持久 envelope、状态表、Raft 命令或快照归档结构。仍在 mutation 锁内固定完整状态，先原子提交数据库，再发布已同步的快照文件。get_current_snapshot 只复用 applied 位置完全匹配的快照，保留“已提交但未发布”后的重建恢复路径。

## 阻塞调用的派发

KLogStateStoreManager 将完整状态操作放入 Tokio blocking 任务；保留原有异步 backend trait，通过当前 runtime handle 执行。mutation 锁在异步侧取得，其 owned guard 交给任务持有；apply、安装、构建和一致页面读取最多派发一个任务。无需 mutation 锁的读取另有 4 个额度，取得额度后才进入 blocking 池。

生产使用的 RocksDbLogStorage 对 vote/committed、追加、截断、purge 和状态读取采用独立的单任务通道；复制日志范围读取最多并发 4 个。序列化、迭代和同步 write 都在阻塞任务内完成。append 的 flush 回调在成功写入后触发。daemon 打开两库及状态库暂存区启动清理也进入 blocking 任务。

快照文件读取/解码、编码/落盘在 SnapshotManager 的单任务额度内执行，保存时移动 KSnapshotData，避免为移出异步线程而额外复制整份 payload。其他文件操作使用 tokio::fs。底层 RocksDbStateStore trait 的直接调用仍是同步引擎适配接口，服务必须经 manager 使用；测试后端 SQLite Raft log 本轮未改。

等待锁或额度期间取消，不派发操作；派发后取消或 HTTP 超时，只停止调用方等待，任务继续完成并持有原锁/额度。不能将超时视为回滚。安装在派发前还持有独占 installation 锁，后续 apply 等待安装完成，避免被已取消但仍在运行的安装覆盖；普通构建不持有这道 apply 锁。所有串行化快照操作也持有 owned 生命周期锁，覆盖一致状态读取、落盘、打开和清理；调用方取消后不会另行开始一份并行发布。清理旧快照先打开要返回的文件，随后在该生命周期内执行，避免 detached cleanup 与另一个加载操作争抢路径。已打开的发送句柄继续持有文件；Windows 上无法删除被打开文件时记录错误，后续清理再尝试。

这是已派发阻塞任务数量的上限。业务查询另有扫描、响应字节及时间预算，并在取消后于下一次遍历检查退出，见 [查询资源设计](query-resources.md)；原生 IO 不可强制中断，仍不是硬实时隔离。外部等待请求仍受已有 listener 并发/超时限制。同步引擎操作不可强制中断。daemon 在原有 listener/Raft 关闭流程后，持有节点身份锁再等待快照和存储 IO 排空，最多五秒；超时或失败走现有非零进程退出路径，避免 runtime 无限等待 blocking 任务，也避免正常退出提前释放节点锁。

## 暂存目录与空间检查

RocksDB checkpoint/backup 的构建与安装都使用 state_store.rocks/.snapshot-work/stage-<UUID>/payload，和状态库处于同一文件系统；默认目录布局下 data_dir 磁盘观测覆盖该位置，复制前的空间检查直接查询工作区文件系统。checkpoint 使用同文件系统的能力；不再为新操作使用系统临时目录。每次操作的 guard 在正常退出、错误或 panic 展开时移除自己的 stage 目录；清理失败记录路径和原因。

状态库成功打开并取得 RocksDB 独占锁、验证格式后，才清理该库 .snapshot-work 中合法 stage-<UUID> 的遗留项。未知名字保留，符号链接只删除链接，不跟随到其他位置；workspace 本身为符号链接则拒绝打开。不会扫描或删除旧版本在系统 /tmp 中留下的目录，避免误删其他节点或仍在工作的实例。

开始复制前检查可用空间：checkpoint/backup 构建参考当前数据库文件及 memtable 大小；checkpoint 安装参考归档文件字节数，backup 安装参考两份归档大小；外层暂存复制和保存参考文件/编码后字节数。不足或查询失败返回存储错误，不装作成功。检查不是空间预留或硬配额：共享磁盘、WAL、restore、compaction 和并行文件活动仍可能增加峰值，RocksDB 构建估算也不保证精确。真正的存储失败仍可能经 OpenRaft 触发 Fatal；它不由业务低磁盘准入阈值直接触发。

daemon 在持有节点目录身份锁、服务启动前清理 snapshots/snapshot.temp 和识别到的 .snapshot_*_save_*、.snapshot_*_install_* 文件。已发布的 snapshot_* 文件、其他文件和目录保留；根目录为符号链接时拒绝清理。接收文件以读写方式打开，使 OpenRaft 写完后可由安装阶段回读；此前只写句柄会在真实传输后产生 Bad file descriptor。普通暂存解码、复制或发布失败也会清理对应的未发布文件。snapshot_id 校验为长度不超过 180 的非空 ASCII 字母、数字、下划线或连字符，不能作为路径穿出快照目录。

## 验证与后续

回归覆盖快照三种后端 roundtrip、状态原子性、故障后恢复、暂存区错误/重启清理、符号链接边界、损坏归档及非法 ID、取消后写入顺序、读取额度保留，以及单线程 runtime 在阻塞快照工作期间继续推进计时器。相关入口见 src/kernel/klog/src/test/state_machine_safety.rs、state_machine.rs 及 state_store/store.rs、state_store/rocksdb.rs、logs/rocksdb.rs 的测试。daemon 的 tests/snapshot_io.rs 在真实三节点中停掉一个 Follower，确认 Leader 已 purge 越过该节点位置后重启，验证必须经快照完成追赶、重启残留清理、业务数据及幂等结果保留。

本轮仍全量编码/解码快照，并保留一致性 mutation 锁；查询扫描/响应字节预算及取消检查已补齐。大状态资源工具测量生产 BackupEngine 状态快照的 RSS/目录空间并逐项验证恢复，见 [查询资源设计](query-resources.md)；仍未完成流式归档、有界内存恢复、快照总字节配额，也未验证 Windows 文件句柄行为。后续根据测量改进，不能用移入 blocking 池代替资源预算。
