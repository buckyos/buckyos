# 环境钩子

「运行 DV」和「运行发布测试」开始前执行设备工作目录里的 `hooks/claim.sh`，结束后执行 `hooks/release.sh`。没有这两个文件时直接跳过。

- `claim.sh` 占用环境。环境正被使用时以非零退出码结束，本次运行随之停止。
- `release.sh` 归还环境。

样例用一个目录当锁，适合一台独占的 DV 机。整机回滚不能放在这里：回滚会带走正在执行命令的 Node Executor。在一轮验收的开始和结束由 `run.mjs`、`reclaim.mjs` 执行配置里的 `dv_reset`。
