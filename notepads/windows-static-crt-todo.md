# Windows 正式出包改用静态 CRT

2026-12-31 · 代码已实现，待 Windows 正式构建和验收 · 关联 [#1025](https://github.com/buckyos/buckyos/issues/1025)

## 目标

Windows 安装包中由我们编译的程序统一静态链接 MSVC 运行库，优先覆盖 `node_daemon.exe` 和 `buckyos_agent_daemon.exe`。保留现有 MSVC 工具链、`computer_driver` 的 C++17 实现及其对 Rust 的 C 接口。

两个 daemon 共用 Windows 桌面驱动，都会调用 `std::mutex`。#1025 现场的 `node_daemon.exe` 在旧版 `MSVCP140.dll` 的加锁路径崩溃，缺少调用栈，具体调用点尚未确认。验收时要证明新产物已消除这条动态依赖。

## 实施

独立 Agent Daemon 的构建与导入检查分别见 `src/tools/package_agent_daemon.py` 和 `.github/scripts/agent_daemon_verify.py` 的 `check_windows_imports`。

- [x] **BuckyOS 服务。** `src/buckyos-build.py` 为显式的 `*-pc-windows-msvc` 发行目标启用 devkit 的 `BUCKYOS_WINDOWS_STATIC_CRT=1`。在现有 Rust 参数后追加 `-C target-feature=+crt-static`，覆盖 `src/bucky_project.yaml` 随包发布的 20 个程序，包括 `node_updater.exe`。
- [x] **Cargo 命令和产物路径。** `buckyos-devkit/src/build_rust.py` 对这些构建显式传递 `--target`，隔离宿主构建脚本和过程宏。检查脚本将暂存的 Rust 程序与 `<target-dir>/<triple>/release/` 中的产物逐个比对。
- [x] **原生依赖。** 保留 `src/kernel/computer_driver/build.rs` 的 `crt-static` 分支。CI 用 `dumpbin /directives` 要求 `computer_native.lib` 有 `/MT` 标记，并拒绝目标原生库中显式的动态 CRT 指令。
- [x] **网关和桌面端。** `cyfs-gateway` 的 Windows 工作流为两个随包程序启用 devkit 的静态 CRT。BuckyOSApp 的 Windows 工作流将同一目标传给 Tauri 并从对应的 release 目录取件。
- [x] **CI 检查。** 三个仓库的 `.github/workflows/build-windows.yml` 在归档前用 `dumpbin /dependents` 检查暂存的 EXE 和 DLL。自编译文件如果导入 `MSVCP140*.dll`、`VCRUNTIME140*.dll` 或 `CONCRT140.dll`，输出文件名和依赖并阻止出包。仅 `libexec/buckyos-tool/runtime/deno.exe` 作为第三方单独报告。

主仓还会直接运行暂存的 `node_daemon.exe --version` 和 `buckyos_agent_daemon.exe --data-dir <临时目录> doctor --json`。CI 检查桌面驱动能返回 Windows 桌面状态，允许无交互会话的 runner 报告桌面不可用。

## 本地验证和合入顺序

- BuckyOS 和网关的 CI 从 `buckyos-devkit@main` 安装工具。静态 CRT 支持已随 devkit 提交 `5ef865d` 合入。主仓忽略本地 `uv.lock`，已有工作区可用 `uv lock --upgrade-package buckyos-devkit` 更新。显式 MSVC 构建遇到旧 devkit 会提前报错。
- Linux 上用真实 Cargo 和小型工程检查了 x64、ARM64 的目标特性与宿主隔离。运行实际 `computer_driver/build.rs`，用 clang-cl 编译最小 C++17 样本，两个架构都在启用静态 CRT 时选择了 `/MT`，默认选择 `/MD`。
- 用 PowerShell 和 Windows 样本验证暂存路径、错误文件和动态依赖拦截。用 LLVM 读取旧开发包的 PE 导入表，两个 daemon 均导入 `MSVCP140.dll` 和 `VCRUNTIME140.dll`，20 个服务端程序、2 个网关程序和桌面客户端均触发拦截。旧包 Deno 未直接导入上述运行库。

## 验收

- [ ] 用正式 Windows 工作流构建并保存 devkit 和 Tauri 的检查日志，核对实际归档文件、原生库指令、两个 daemon 的导入表和第三方运行库依赖。
- [ ] 分别在未安装 VC++ v14 x64 运行库和仅装有 `14.36.32532.0` 的 Windows 10 x64 虚拟机上，直接运行待打包的两个 daemon，避免安装器先升级运行库而掩盖问题。验证启动、桌面状态探测、截屏和 UI Automation 操作，确认无 #1025 所述崩溃。
- [ ] 用正式 Lite 包验证全新安装和覆盖升级，检查节点、网关和桌面客户端能正常启动。用同一份源码、同一工具链和压缩配置对比改动前后的 EXE 与安装包大小，记录实际增量。

本次保留安装器的 `vc_redist_min_version` 检查和离线运行库。待第三方组件依赖核实后，再决定是否移除。运行库升级返回 `3010` 时的重启处理继续由 #1025 跟踪。
