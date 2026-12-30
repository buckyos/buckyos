# klog 持续验证门禁本机验收（2026-12-30）

基于 `feature/klog` 的 `36e16dca8`，本轮仅修改测试入口、场景清单、CI 配置及文档；未提交、推送或创建 PR。三台 VM 的规模/长跑由操作者执行，本轮没有连接 VM。

## 实现范围

- CI 通过 `run_validation.py --suite ci --online --timeout 360` 执行非手动 unit/cluster、Python 判定回归和 doctest；workspace Cargo 排除两个 klog package，避免重复运行。
- Cargo 构建后枚举全部 Rust target 和 ignored 集合，逐例检查场景映射或精确排除理由。空/失效 glob、无映射、重复/失效排除、排除冲突、失效同源引用与 ignored 未启用均失败。
- 现有两个同源直方图副本排除并关联 `unit-benchmark`。Python 自动发现完整用例名并核对执行数，空集合、导入失败、skipped 或失败不能通过。
- `result.json` 补工具链、Cargo.lock、工作流和选择/超时信息；CI 始终发布白名单 `ci/` 报告，包含结果、覆盖清单和摘要，不上传原始失败日志、配置、测试私钥和状态库。
- 新增 17 项门禁负例/回归，原有 Python 用例继续执行。构建失败后仍运行 Python，失败优先级不被后续通过覆盖。

## 本机验证

```bash
CXXFLAGS='-include cstdint' CARGO_BUILD_JOBS=6 uv run --no-project --offline python src/kernel/klog_daemon/tools/run_validation.py --suite ci --output src/target/klog-validation/ci-gate-local-20261230
uv run --no-project --offline python src/kernel/klog_daemon/tools/run_validation.py --scenario unit-runner --output src/target/klog-validation/ci-gate-runner-final-20261230
python3 -m unittest discover -s .github/scripts -p 'test_workflows.py'
```

- 完整本机选择集：254 个 Rust 用例、103 个 Python 回归通过；报告计 255 项（Python 套件计 1 项），零失败/未执行。
- 构建、全量清单审核、doctest 阶段通过；无 doctest 示例不增加通过用例数。
- 29 个 Rust target 共 279 例，277 例有场景映射、2 例有明确同源排除。手动项只做枚举，不计为已执行。
- CI 超时按既有成员四组合手册设为 360 秒。完整本机轮次使用默认 180 秒并通过；此后仅调整工作流超时、重跑全部 103 个 Python 回归及 4 个工作流规则测试，均通过。最终 runner 报告源码摘要与当前文件一致；完整轮次的工作流摘要保留当时版本，没有覆盖旧记录。
- YAML 解析、Python AST、TOML 和 `git diff --check` 通过；归档文件白名单及不得包含原始错误/命令/现场路径的检查通过。

完整现场：`src/target/klog-validation/ci-gate-local-20261230/`；最终 Python 验证：`src/target/klog-validation/ci-gate-runner-final-20261230/`。两者均为本机生成目录，不提交 Git。

## 边界与文档联动

未运行 GitHub Actions、整个 Rust workspace、安装构建、系统 DV、VM/规模/长跑或定时多 seed。云端 runner 实际耗时和工作流衔接仍待后续推送后验证。定时回归和人工晋级维持独立层级。

更新 `design/klog/validation.md` 与 `design/klog/test-coverage.md`。已核对 `doc/zh_CN`、`sdk/zh_CN` 与内置手册：公开文档仍描述 klog 未随系统发布，内置手册没有该专用验证入口，故无需改动。没有服务协议、共享类型、落盘格式、第三方依赖或安装/scheduler 接入变更。
