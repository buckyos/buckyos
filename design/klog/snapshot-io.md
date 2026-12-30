# klog 快照暂存空间与阻塞 IO

## 范围与不变量

阻塞 IO 派发与取消规则沿用本节；后续流式归档已将快照升到独立版本 5，并增加状态目录布局 1。Raft envelope/状态表仍为 4，详见 [流式快照与资源预算](snapshot-streaming.md)。构建只在 mutation 锁内固定完整状态和元数据，随后在锁外备份/归档；安装先原子提交数据库，再发布已同步的快照文件。get_current_snapshot 复用不超过 applied 且覆盖本次启动恢复下界的快照，保留“已提交但未发布”后的重建恢复路径。

## 阻塞调用的派发

KLogStateStoreManager 将完整状态操作放入 Tokio blocking 任务；保留原有异步 backend trait，通过当前 runtime handle 执行。mutation 锁在异步侧取得，其 owned guard 交给任务持有；apply、安装、一致页面读取以及构建捕获阶段共享这个串行通道。构建另有一个贯穿捕获/物化的额度：固定 checkpoint 后在同一 blocking 任务中释放 mutation，之后的 BackupEngine、归档和同步与业务修改并行。无需 mutation 锁的读取另有 4 个额度，取得额度后才进入 blocking 池。

生产使用的 RocksDbLogStorage 对 vote/committed、追加、截断、purge 和状态读取采用独立的单任务通道；复制日志范围读取最多并发 4 个。序列化、迭代和同步 write 都在阻塞任务内完成。append 的 flush 回调在成功写入后触发。daemon 打开两库及状态库暂存区启动清理也进入 blocking 任务。

快照文件首次读取/解码、编码/落盘在 SnapshotManager 的单任务额度内执行，通过文件范围引用流式处理 KSnapshotData，避免复制整份 payload。已发布快照缓存持有经验证的元数据和文件引用，每次发送独立派发打开文件的 blocking 操作，不等待该单任务额度或构建生命周期锁；打开任务自身持有引用，取消等待不提前释放路径。其他文件操作使用 tokio::fs。底层 RocksDbStateStore trait 的直接调用仍是同步引擎适配接口，服务必须经 manager 使用；测试后端 SQLite Raft log 本轮未改。

等待锁或额度期间取消，不派发操作；派发后取消或 HTTP 超时，只停止调用方等待，任务继续完成并持有所需锁/额度；构建在捕获后释放 mutation，但保留独立构建额度直到物化结束。不能将超时视为回滚。安装在派发前还持有独占 installation 锁，后续 apply 等待安装完成，避免被已取消但仍在运行的安装覆盖；普通构建不持有这道 apply 锁。构建、安装和缓存未命中的恢复重建持有 owned 生命周期锁，覆盖一致状态读取、落盘、打开和清理；调用方取消后不会另行开始一份并行发布。已发布缓存读取先取得 installation 读锁，核对 applied 和启动恢复下界后独立打开文件；安装中不会返回旧缓存，普通构建期间可继续向离线 Follower 提供旧归档。清理旧快照先打开要返回的文件，随后在该生命周期内执行，避免 detached cleanup 与另一个加载操作争抢路径。已打开的发送句柄继续持有文件；Windows 上无法删除被打开文件时记录错误，后续清理再尝试。

这是已派发阻塞任务数量的上限。业务查询另有扫描、响应字节及时间预算，并在取消后于下一次遍历检查退出，见 [查询资源设计](query-resources.md)；原生 IO 不可强制中断，仍不是硬实时隔离。外部等待请求仍受已有 listener 并发/超时限制。同步引擎操作不可强制中断。daemon 在原有 listener/Raft 关闭流程后，持有节点身份锁再等待快照和存储 IO 排空，最多五秒；超时或失败走现有非零进程退出路径，避免 runtime 无限等待 blocking 任务，也避免正常退出提前释放节点锁。

## 暂存目录与空间检查

RocksDB checkpoint/backup 的构建与安装都使用 state_store.rocks/.snapshot-work/stage-<UUID>/payload，和状态库处于同一文件系统；默认目录布局下 data_dir 磁盘观测覆盖该位置，复制前的空间检查直接查询工作区文件系统。checkpoint 使用同文件系统的能力；不再为新操作使用系统临时目录。每次操作的 guard 在正常退出、错误或 panic 展开时移除自己的 stage 目录；清理失败记录路径和原因。

状态库成功打开并取得 RocksDB 独占锁、验证格式后，才清理该库 .snapshot-work 中合法 stage-<UUID> 的遗留项。未知名字保留，符号链接只删除链接，不跟随到其他位置；workspace 本身为符号链接则拒绝打开。不会扫描或删除旧版本在系统 /tmp 中留下的目录，避免误删其他节点或仍在工作的实例。

开始复制前检查文件系统余量并从节点共享预算预留空间，覆盖接收、构建、安装、已发布快照和退役 generation；配置、预留公式与原生 IO 的限制见 [流式快照设计](snapshot-streaming.md)。这不是文件系统硬配额，原生 backup/restore/flush 和共享磁盘活动仍可能超出估算或触发存储错误/Fatal。

daemon 在持有节点目录身份锁、服务启动前清理 旧的 snapshots/snapshot.temp 和识别到的 .snapshot_*_save_*、.snapshot_*_install_*、.snapshot_*_receive_* 文件。已发布的 snapshot_* 文件、其他文件和目录保留；根目录为符号链接时拒绝清理。接收文件使用独立名称，以读写方式打开，并由 SnapshotFile 在写入时限制大小，使 OpenRaft 写完后可由安装阶段回读；此前只写句柄会在真实传输后产生 Bad file descriptor。普通暂存解码、复制或发布失败也会清理对应的未发布文件。snapshot_id 校验为长度不超过 180 的非空 ASCII 字母、数字、下划线或连字符，不能作为路径穿出快照目录。

## 验证与后续

回归覆盖快照三种后端 roundtrip、状态原子性、故障后恢复、暂存区错误/重启清理、符号链接边界、损坏归档及非法 ID、取消后写入顺序、读取额度保留，以及单线程 runtime 在阻塞快照工作期间继续推进计时器。相关入口见 src/kernel/klog/src/test/state_machine_safety.rs、state_machine.rs 及 state_store/store.rs、state_store/rocksdb.rs、logs/rocksdb.rs 的测试。daemon 的 tests/snapshot_io.rs 在真实三节点中停掉一个 Follower，确认 Leader 已 purge 越过该节点位置后重启，验证必须经快照完成追赶、重启残留清理、业务数据及幂等结果保留。

生产快照现已流式归档，使用完整候选 generation 原子安装，并增加节点共享空间预算；一致性 mutation 锁限定在捕获阶段；安装仍按原有锁边界执行。分阶段计时、准备态资源和并发回归见下面设计。资源基线、格式边界和未覆盖平台见 [流式快照设计](snapshot-streaming.md)。
