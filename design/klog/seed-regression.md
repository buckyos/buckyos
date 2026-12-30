# klog 多 seed 定时回归

入口是 `src/kernel/klog_daemon/tools/run_seed_regression.py`。它只启动本机测试进程，不连接三台专用 VM、不挂载故障盘、不执行规模基线。每个 seed 用新的子目录和统一 runner 执行独立参考模型、历史检查器负例、响应丢失/切主及并发 CAS/强读历史；每批再执行一次固定清理恢复、成员压力及四个缩容/替换组合。这些固定交叉场景不声称按 seed 随机生成。

## 执行与重放

仓库根目录执行：

```bash
CARGO_INCREMENTAL=0 CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6 uv run --no-project --offline python src/kernel/klog_daemon/tools/run_seed_regression.py --seeds 7 42 24301
CARGO_INCREMENTAL=0 CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6 uv run --no-project --offline python src/kernel/klog_daemon/tools/run_seed_regression.py --base-seed 20261230 --seed-count 4
```

显式 seed 或连续 seed 二选一，1～16 个、不得重复、限制在 u64 范围。默认 `[1,42,24301]`；每例默认 360 秒，整批默认 5400 秒，通过 `--timeout` / `--budget-seconds` 配置，整批最多 24 小时。`--skip-cross` 可仅做种子回归，报告明确省略交叉场景。`--online` 才允许 Cargo 访问依赖。每次输出目录必须不存在，不覆盖原失败轮次；中断通过已有 owned process-group 清理子 runner 及其测试进程。

模型使用 `KLOG_TEST_SEED` 生成有界操作序列，同一序列核对内存、RocksDB Enumerate、Checkpoint、BackupEngine 四种存储组合，并交叉快照、重开、TTL、GC、retention、CAS 和分页。未设置该变量时保留原来的三个固定 seed。`KLOG_MODEL_REPLAY` 与显式 seed 互斥，重放实际 `model-trace-*.json`；批量入口清除继承的 model/history replay 环境，避免旧回放文件覆盖新 seed。

并发历史依据 seed 打乱五个操作的发起顺序，分配三个节点及 0～7 ms 延迟，保留 CAS 竞争、跨 key 写入、强读及后续删除/ABA 检查。保存请求计划和实际业务历史；seed 可重放输入和计划，不能保证 OS 调度、选主或完成顺序相同。准确诊断使用保存的 `history.json` 和模型 trace，工具链及依赖版本由子报告记录。

只有子报告真正通过、选择范围一致且所有用例已执行，才校验两个 `seed-receipt.json`：模型必须证明所请求 seed、四种存储与非空有界操作序列；并发历史必须证明相同 seed 和五个操作计划。漏传 seed、旧默认序列、回执缺失、后端遗漏、空执行、子进程非零或预算耗尽均不能通过。失败后可继续其余 seed，但后续通过不覆盖原失败。

## 定时入口与结果

`.github/workflows/klog-regression.yml` 配置每天 02:23 UTC 及手动触发。每批以 UTC 日期 `YYYYMMDD` 为首个 seed，连续四个；先运行 Python 判定回归，再做整批本机回归。工作流使用现有 Rust/action 版本，不引入新依赖。尚未推送的本地配置不会启动 GitHub 定时任务；schedule 需合入默认分支后才生效。

根报告记录所有 seed、每轮阶段和状态；`seed-<数值>/result.json` 保留各自完整统一报告。成功时保留 model trace、seed 回执和历史副本，删除测试数据库和凭据；失败时保留现场。`ci/` 只归档裁剪摘要及每个子轮的白名单报告，不上传原始配置、私钥、数据库、模型/业务原始历史。run ID 和 attempt 区分云端轮次，报告缺失或未完成不能通过。

本轮本机多 seed、实际设备故障和失败诊断见 [验收记录](../../notepads/klog-seeds-device-2026-12-30.md)。

本机通过不代替云端 runner、VM 大状态/长跑、真实存储故障或物理故障域验收。多 seed 也不等价于分支覆盖率或对任意并发历史的证明。

## 对应实现

- `src/kernel/klog_daemon/tools/run_seed_regression.py`
- `src/kernel/klog_daemon/tools/tests/test_seed_regression.py`
- `src/kernel/klog_daemon/tests/{state_model,business_history}.rs`
- `src/kernel/klog_daemon/tests/common/mod.rs`
- `src/kernel/klog_daemon/tools/run_validation.py`
- `.github/workflows/klog-regression.yml`
