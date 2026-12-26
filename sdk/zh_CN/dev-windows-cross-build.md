# 在 Linux 上交叉编译 Windows 开发包

开发 Windows 版时，官方推荐使用 [Windows 原生开发环境](dev-environment.md)。如果你的日常开发机运行 Linux，可以用它构建 Windows x64 Lite 开发包，只在运行和测试时使用 Windows 真机或虚拟机。测试机无需安装 Rust、Visual Studio、Node.js 或 Windows SDK。

这条路径生成未签名的 ZIP，包含节点、网关、Web 桌面、命令行工具和 Windows Deno。检出桌面客户端源码后还会包含 BuckyOSApp。测试范围是单节点 Lite 开发 Zone。正式安装、签名、升级、开机自启和 WSL 容器仍需按各自的 Windows 流程验证。

## 准备 Linux 主机

已验证的组合是 Debian 13 x64 构建、Windows 10 x64 虚拟机运行。先按[搭建开发环境](dev-environment.md)准备 Git、Rust stable（用 rustup 安装）、Python 3.12 及以上、uv、Node.js、npm、pnpm、Linux Deno、C/C++ 工具链和 CMake。Lite 不需要 Docker。还需要 Bash、Clang 和 LLVM（含 clang-cl、llvm-lib、llvm-readobj）、NASM、Perl、Make、curl、file、tar 和 xz。在 Debian 13 上可以用下面的命令补齐工具。

```bash
sudo apt-get install clang-19 llvm-19 nasm perl make curl file tar xz-utils
```

把源码放在同一个父目录下，已有的仓库跳过克隆。建议源码和缓存路径不含空格。

```bash
git clone --branch main https://github.com/buckyos/buckyos.git
git clone --branch main https://github.com/buckyos/cyfs-gateway.git
git clone --branch main https://github.com/buckyos/buckyos-websdk.git
# 需要测试桌面客户端时再克隆
git clone --branch main https://github.com/buckyos/BuckyOSApp.git
cd buckyos
```

以下 Linux 命令都在 `buckyos` 仓库根目录以普通用户运行。首次准备会联网下载工具链和依赖。请先阅读[微软 Windows SDK 和 Visual C++ 运行库许可](https://go.microsoft.com/fwlink/?LinkId=2086102)，同意后再运行带有 `--accept-ms-license` 的命令。

```bash
uv run src/tools/windows_dev/build.py --prepare --accept-ms-license
uv run src/tools/windows_dev/build.py
(cd windows-dev && sha256sum -c buckyos-lite-x64-dev.zip.sha256)
```

`--prepare` 通过 cargo-xwin 准备 MSVC 目标的 SDK 和 CRT，下载与当前 Rust 匹配的 Windows 标准库，按各工作区的 Cargo.lock 构建静态 OpenSSL，并准备 WebSDK、前端和可选客户端的依赖。不存在的 Cargo.lock 会在首次获取依赖时生成。再次使用已有的 SDK 缓存时可直接执行 `--prepare`。更新 Rust、锁文件、WebSDK 或前端依赖后，建议重新运行准备步骤。

默认优先使用已构建的 ext-core Windows Deno。缺少该文件时，准备步骤按仓库清单下载并校验 Windows x64 的 Deno 压缩包。也可以设置 `BUCKYOS_WINDEV_DENO` 指向可信的 x64 `deno.exe`。Linux 上构建 Web 资源仍需本机 Deno。首次构建系统测试应用或其源码变化时，需要联网获取依赖许可信息。

## 在 Windows 中验证

开发 Zone 使用公开的测试身份。请使用隔离测试机，不要放入真实数据。先确保没有其他 BuckyOS 节点占用端口。测试机需要 Microsoft Visual C++ x64 运行库，图形客户端还需要 WebView2 Runtime。

1. 复制 `windows-dev/buckyos-lite-x64-dev.zip` 到 Windows，解压到新的本地目录，例如 `C:\buckyos-dev`。完整包建议每次使用新目录。
2. 在该目录打开命令提示符，执行 `check-binaries.cmd` 检查程序能否加载。执行 `start-dev.cmd`，保持窗口打开。首次启动用随包 Deno 离线生成 Lite 配置，随后在前台运行节点。脚本不会注册服务或开机启动项。
3. 等待服务启动，另开命令提示符，在同一目录运行 `check-running.cmd` 和 `check-http.cmd`。前者检查 7 个核心进程和 6 个本机端口，后者用 Windows 自带的 curl.exe 检查桌面、应用清单和控制面板的两个公开接口。
4. 在测试机浏览器访问 `http://test.buckyos.io/`。网关按域名路由，直接打开 IP 地址可能返回 403。若浏览器不能访问，先看 `check-http.cmd` 的结果。该脚本只为当前请求把测试域名解析到回环地址，不改系统 DNS。若包内有 `start-app.cmd`，可用它打开原生客户端。

运行后的目录包含身份和本机状态。请只传递构建生成的 ZIP。排查失败时，先看启动窗口和 `logs\` 下的服务日志。

## 日常迭代

| 在 Linux 仓库根目录运行 | 产物或效果 |
| --- | --- |
| `uv run src/tools/windows_dev/build.py` | 编译并重新组装完整开发包 |
| `uv run src/tools/windows_dev/build.py --only node_daemon` | 生成 `windows-dev/patch-node_daemon.zip` |
| `uv run src/tools/windows_dev/build.py --only app` | 生成含桌面客户端和许可证的 `patch-app.zip` |
| `uv run src/tools/windows_dev/build.py --help` | 列出可单独构建的模块 |
| `uv run src/tools/windows_dev/build.py --stage-only` | 复用最近编译的程序和 Web 资源，重新组装完整包 |
| `uv run src/tools/windows_dev/build.py --refresh-systest` | 构建完整包并强制重建系统测试应用 |

单模块补丁保留安装路径。退出客户端，停止测试节点并确认子进程都已退出，再覆盖解压到原测试目录并重新启动。完整包和补丁各自更新，修改多个模块或配置时请重新构建完整包。

构建使用当前工作区的源码。为避免夹带本机运行数据，静态 rootfs 模板从各仓库的 Git HEAD 按模块清单提取，未提交的模板改动不会进入 ZIP。Linux 上已安装的节点和 `src/rootfs` 不会被更新。默认工具链与构建缓存位于 `.win-dev/`，分阶段日志位于 `.win-dev/logs/`。需要更换缓存路径时，在准备和构建阶段使用同一个 `BUCKYOS_WINDEV_DIR`。用 `--out <目录>` 可更改 ZIP 输出目录。

## 对应实现

- `src/tools/windows_dev/build.py`、`src/tools/windows_dev/assets.py`、`src/tools/windows_dev/stage.py`
- `src/tools/windows_dev/bootstrap.sh`、`src/tools/windows_dev/env.sh`、`src/tools/windows_dev/build-node`、`src/tools/windows_dev/build-gateway`、`src/tools/windows_dev/build-app`
- `src/tools/windows_dev/vm/`、`src/bucky_project.yaml`、`src/make_config.ts`、`publish/exttool/ext-core/official-sources.json`
