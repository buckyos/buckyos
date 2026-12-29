# 在 Linux 上构建 BuckyOS 全部产物

日常使用 Linux x64 物理机时，可以在本机编译节点、制作 Linux 安装包和 Windows x64 Lite 开发包，把 Windows 虚拟机留给运行和测试。**官方仍推荐在 Windows 上开发 Windows 版。** 正式发布还需要各目标平台的构建和验证环境。

先[准备构建机和源码](#1-准备构建机和源码)，再按需要选择。只做 Windows 开发包可以直接跳到第 6 节。

| 想得到的产物 | 步骤 | 到哪里找 |
| --- | --- | --- |
| Linux 节点、网关、Web 桌面、SDK/CLI、内置应用 | [第 2 节](#节点和网关) | 两个仓库各自的 `src/rootfs/`，单独打包的 SDK 在 `publish/` |
| 独立 Agent Daemon | [第 2 节](#独立-agent-daemon) | `dist/agent-daemon/` 中的 `.tar.gz` 和 `.sha256` |
| AIOS 和 ExtTool 镜像、扩展工具包 | [第 3 节](#3-构建扩展工具和-docker-镜像) | 本地 Docker、`src/rootfs/bin/ext-tools/`、`publish/exttool/` |
| Linux DEB、RPM 或主组件和网关的独立归档 | [第 4 节](#4-制作-linux-安装包和组件归档) | 示例把安装包放在 `$out`，组件归档放在 `publish/` |
| Linux ARM64 程序 | [第 5 节](#5-在-x64-linux-上交叉编译-arm64) | 两个仓库的 `src/rootfs/`，整包在 ARM64 Linux 验证 |
| Windows x64 Lite 开发 ZIP | [第 6 节](#6-在-x64-linux-上构建-windows-开发包) | `windows-dev/buckyos-lite-x64-dev.zip` |

## 1. 准备构建机和源码

以下示例使用 Bash。准备一台能联网下载依赖的 Linux x64 主机，先检查 `df -h . /tmp "$HOME"`。Rust 编译占用的临时空间可能比最终产物大得多。

- 在一台多次构建的开发机上，Linux x64 musl 的 BuckyOS 和网关目标目录合计约 23 GiB。这个数只包含这两个编译目录，还要给源码、依赖、打包暂存和 Docker 镜像留空间。
- 已经能构建 Linux 版的开发者，建议为 Windows x64 交叉编译**额外预留 30 GiB**，经常迭代可留 40 GiB。缓存共享程度和是否编译原生客户端都会影响占用。
- 内存紧张时可先执行 `export CARGO_BUILD_JOBS=2`，降低 Rust 并行编译的内存峰值。

在同一个父目录检出源码。已有的仓库跳过克隆。只做 Linux 节点时可省略 `buckyos-websdk`，此时使用 npm 的 `buckyos@latest`。Windows 完整开发包需要本地 WebSDK 源码。`BuckyOSApp` 只在需要 Windows 原生桌面客户端时检出，Web 桌面已经在主仓库里。

```bash
git clone --branch main https://github.com/buckyos/buckyos.git
git clone --branch main https://github.com/buckyos/cyfs-gateway.git
git clone --branch main https://github.com/buckyos/buckyos-websdk.git
# 可选
git clone --branch main https://github.com/buckyos/BuckyOSApp.git
cd buckyos
python3 devenv.py --dry-run --skip-buckyos-dir
python3 devenv.py --skip-buckyos-dir
```

`--skip-buckyos-dir` 跳过准备本机 `/opt/buckyos`。不做镜像和容器测试可再加 `--skip-docker`。只构建 Windows Lite 时还可加 `--skip-cross-tools`，省去 Linux musl 工具链。

新开终端让 PATH 生效，回到 **`buckyos/` 仓库根目录**。下文所有命令都从这里以普通用户执行，括号内的 `cd` 只影响该组命令。

检查 Rust stable 和 rustup、C/C++、CMake、Python 3.12+、uv、Node.js、npm、pnpm 和 Deno。构建 Linux x64 musl 时，最后一条命令应列出四个工具的路径，尤其要确认有 `g++`。版本选择及各发行版的安装说明见[搭建开发环境](dev-environment.md)。

```bash
rustc -V
rustup target list --installed
uv run python -V
node -v && npm -v && pnpm -v && deno --version
cmake --version
command -v x86_64-linux-musl-{gcc,g++,ar,ranlib}
```

## 2. 构建 Linux 本机产物

### 节点和网关

下面显式选择 Linux x64 主组件 CI 使用的 Rust 目标。网关是独立项目，使用 devkit 的 `buckyos-build`。主仓库使用 `buckyos-build.py`，它还会准备 SDK/CLI、Agent 工具和许可证文件。两个仓库的 `uv run` 会各自准备 Python 依赖。

```bash
target=x86_64-unknown-linux-musl
(cd ../cyfs-gateway/src && uv run buckyos-build --app=cyfs-gateway --target="$target") &&
  (cd src && uv run buckyos-build.py --app=buckyos --target="$target")
```

构建结束后检查架构、版本和主要文件。Linux x64 上三个可执行文件都应显示 x86-64。

```bash
file ../cyfs-gateway/src/rootfs/bin/cyfs-gateway/cyfs_gateway \
     src/rootfs/bin/node-daemon/node_daemon src/rootfs/libexec/buckyos-tool/runtime/deno
src/rootfs/bin/node-daemon/node_daemon --version
src/rootfs/libexec/buckyos-tool/runtime/deno --version
node src/rootfs/libexec/buckyos-tool/cli/launcher.mjs --help
test -s src/rootfs/bin/control-panel/web/index.html
ls -lh src/rootfs/data/cache/*.pikg
```

Web 桌面在 `bin/control-panel/web/`，激活页在 `bin/node-active/`，OpenDAN Web 界面在 `bin/opendan/web/`。`data/cache/` 下应能看到 Jarvis、文本编辑器和系统测试应用的 `.pikg`。本地 WebSDK 源码构建失败时会中止，请修复该仓库的依赖或源码后重试。

到这里可以把结果交给测试机。要安装到服务器，见[部署与运维](enterprise/deploy.md)。要在本机运行开发 Zone，按[搭建开发环境](dev-environment.md)安装网关、启动并执行 `uv run src/check.py --wait 60`。**只构建时不要运行 `uv run build.py` 或 `start.py --all`**，前者默认还会安装和启动，后者会重新生成配置和身份。

### 单独保留 SDK/CLI 的 npm 包

主构建会将 SDK/CLI 展开到 `src/rootfs/libexec/buckyos-tool/`，中间生成的 npm 包随临时目录清理。要拿到单独的 `publish/buckyos-<版本>.tgz`，用同级 WebSDK 源码打包。以下步骤不会上传到 npm。

```bash
(cd ../buckyos-websdk && pnpm install --frozen-lockfile && pnpm run build &&
  npm pack --ignore-scripts --pack-destination ../buckyos/publish)
```

### 独立 Agent Daemon

只需要独立守护进程时，可跳过节点和网关。准备带 `readelf` 的 binutils，在同架构 Linux 上执行以下命令。打包器会编译并运行程序读取版本，验证脚本还会解包、核对清单和摘要、执行 `doctor --json` 并检查动态依赖。

```bash
target=x86_64-unknown-linux-musl
uv run src/tools/package_agent_daemon.py --target "$target" --output dist/agent-daemon &&
  uv run .github/scripts/agent_daemon_verify.py --dist dist/agent-daemon --target "$target"
```

如果已完成同一目标的节点构建，打包命令可以加 `--binary src/rootfs/bin/buckyos-agent-daemon/buckyos_agent_daemon` 复用现有程序。ARM64 Linux 上把目标换成 `aarch64-unknown-linux-gnu`。只编译模块时可用 `(cd src && uv run buckyos-build.py --agent-daemon)`，跳过 Web 和 SDK/CLI 的准备。

## 3. 构建扩展工具和 Docker 镜像

### 扩展工具

节点构建会尝试准备扩展工具，下载失败也可能继续构建。需要交付这些工具时，显式执行下面的命令并检查结果。默认取仓库指定版本的 ext-core，同时生成 ext-fonts 和 ext-model-loader 的包。

```bash
uv run src/tools/prepare_ext_tools.py --platform linux-x86_64 &&
  ls -lh src/rootfs/bin/ext-tools/{ext_tools.json,ext-*.tar.gz}
```

要从头制作 ext-core，或需要测试本地修改时，执行下面这组命令。`publish/exttool/ext-core/dist/` 会生成二进制归档、对应源码归档和 `manifest.json`。一并保存这些文件，分发要求见[许可证与发行材料](../../doc/zh_CN/licensing.md)。

```bash
PYTHON="$(uv run python -c 'import sys; print(sys.executable)')" \
  publish/exttool/ext-core/build.sh --platform linux-x86_64 --archive &&
  uv run src/tools/prepare_ext_tools.py --platform linux-x86_64 \
    --local publish/exttool/ext-core/payload/linux-x86_64
```

ARM64 Linux 的平台名是 `linux-aarch64`。制作 Windows 的 ext-core 可指定 `windows-x86_64`，Linux 上还需要 msitools 的 `msiextract`。macOS 的 ext-core 要在 Mac 上构建。要单独生成另外两种工具的归档，在各自目录的 `dist/` 查看结果。

```bash
uv run publish/exttool/ext-fonts/build.py --archive
uv run publish/exttool/ext-model-loader/build.py --archive
```

需要把扩展工具打成 `.pikg` 时，先备齐该包清单声明的所有平台文件。以 ext-fonts 为例，和主构建一样用 Node.js 调用第 2 节生成的 CLI，结果在 `publish/exttool/ext-fonts/dapp_dist/`。ext-model-loader 也可以在自己的目录中执行相同步骤。

```bash
(
  cli="$PWD/src/rootfs/libexec/buckyos-tool/cli/launcher.mjs"
  cd publish/exttool/ext-fonts &&
    node "$cli" pikg doctor dapp_meta --catalog .. &&
    node "$cli" pikg build dapp_meta &&
    node "$cli" pikg pack dapp_dist
)
```

### 容器镜像

准备可用的 Docker Engine 和 Buildx。AIOS 镜像运行 OpenDAN，ExtTool 镜像用来初始化节点工具卷。下面使用本地测试标签，不推送镜像，也不修改当前节点的镜像配置。

```bash
docker buildx inspect --bootstrap
./build_aios --image local/aios-test --arch amd64 --reuse-cargo-target
./build_exttool --image local/exttool-test --arch amd64
docker image inspect local/aios-test:latest-amd64 local/exttool-test:latest-amd64 \
  --format '{{.Architecture}} {{.Id}}'
docker run --rm local/exttool-test:latest-amd64 sh -ec \
  'test -s seed/ext_tools.json && test -s seed/ext-core-*.tar.gz'
```

本地 ExtTool 构建在无法取得工具包时可能只带缓存，最后一条命令检查镜像里的实际内容。要生成 ARM64 镜像，把两处 `--arch amd64` 换成 `--arch aarch64`，镜像标签后缀也改为 `aarch64`。先确认 Buildx 支持 `linux/arm64`，并准备 ARM64 musl 工具链。日常调试用的 `./build_aios --local-test` 会改写已安装节点的 `etc/devenv.json`，只在要切换运行镜像时使用。

如果本机已使用同一个镜像标签，重新构建该标签会让节点自动重建使用它的容器。要先独立验证，可给 `--image` 传一个未使用的本地名称。AI Workspace 报 `AGENT_MACRO_UNSUPPORTED` 时，用 `docker inspect --format '{{.Image}}' <容器名>` 对比运行中的镜像 ID。只更新宿主机的 OpenDAN 不会更新容器内的程序。节点以只读方式挂载 Tool 脚本和 SDK，镜像内的 `/opt/buckyos/libexec/buckyos-tool/runtime/deno` 指向镜像自带的 `/opt/buckyos/bin/opendan/deno`，用于校验宏命令。

## 4. 制作 Linux 安装包和组件归档

### DEB 和 RPM

从源码直接制作安装包可以跳过第 2 节。`make_local_pkg.py` 会重新构建主仓库和网关，合并文件并生成 `release` 网络配置。准备 `dpkg-deb`，需要 RPM 时再准备 `rpmbuild`、`rpm`、`rpm2cpio` 和 `cpio`。在与目标架构相同的 Linux 上打包和验证。

**准备阶段会清空 `$BUCKYOS_BUILD_ROOT/buckyos`。** 下面在主目录创建专用暂存目录，请勿指向已安装的节点。所在文件系统需要允许执行程序。`--skip-cargo-update` 跳过两个仓库的显式 `cargo update`。以下命令在同一终端执行。

```bash
git submodule update --init src/publish
BUCKYOS_BUILD_ROOT=$(mktemp -d "$HOME/buckyos-pkg.XXXXXXXX")
export BUCKYOS_BUILD_ROOT
out="$BUCKYOS_BUILD_ROOT/packages"
mkdir -p "$out"
uv run make_local_pkg.py build-pkg --edition full --format deb \
  --skip-cargo-update --out-dir "$out" &&
  uv run make_local_pkg.py verify-pkg "$out"/*.deb
```

需要同一架构、版本、产品配置的 RPM 时，复用上一步成功生成的暂存目录。只做 RPM 时，把第一组命令的 `deb` 换成 `rpm`，正常执行准备步骤。

```bash
uv run make_local_pkg.py build-pkg --format rpm --skip-prepare --out-dir "$out" &&
  uv run make_local_pkg.py verify-pkg "$out"/*.rpm
ls -lh "$out"
```

示例把产物集中在 `$out`。省略 `--out-dir` 时，Full 包写入 `publish/buckyos-linux-<amd64或arm64>-<版本>.deb` 或 `.rpm`。要生成 Lite 包，在准备阶段改用 `--edition lite`。改动代码、架构或版本后都要重新准备。

Full 默认不内嵌容器镜像。要随包提供两张镜像，在第 3 节的构建命令中把 `--image` 分别设为 `paios/aios` 和 `paios/exttool`，注意会更新本机同名标签。确认本地已有对应架构的 `latest-amd64` 或 `latest-aarch64` 后，给 Full 的 `build-pkg` 加 `--paios-images local`。验证时加 `--require-paios-images --require-ext-tools` 可以同时检查镜像和扩展工具归档。Lite 不带容器镜像。

`verify-pkg` 检查包内容。实际安装、升级和服务启动测试请放在目标系统的测试机上，按[部署与运维](enterprise/deploy.md)准备网络配置并激活。

### 分别生成主组件和网关归档

需要按组件交付时，在第 2 节完成 x64 节点和网关构建后运行下面的命令。两个组件各自读取版本并生成安装描述。输出为 `publish/buckyos-linux-amd64-<版本>.tar.gz` 和 `publish/cyfs-gateway-linux-amd64-<版本>.tar.gz`。示例使用本地资源，正式流水线还会按配置写入发布用的镜像和扩展工具清单。

```bash
(
  set -euo pipefail
  for component in buckyos cyfs-gateway; do
    if [[ $component == buckyos ]]; then
      repo=.
      binary=bin/node-daemon/node_daemon
    else
      repo=../cyfs-gateway
      binary=bin/cyfs-gateway/cyfs_gateway
    fi
    stage=$(mktemp -d "$HOME/buckyos-stage.XXXXXXXX")
    root="$stage/buckyos"
    mkdir "$root"
    (cd "$repo/src" && uv run buckyos-install --app="$component" --all --target-rootfs="$root")
    version=$("$root/$binary" --version | grep -oE '[0-9]+(\.[0-9]+)*\+build[0-9]{6}')
    uv run "$repo/.github/scripts/write-install-descriptor.py" \
      --project "$repo/src/bucky_project.yaml" --component "$component" \
      --root "$root" --platform amd64-linux --version "$version"
    if [[ $component == buckyos ]]; then
      uv run .github/scripts/verify-staged-updater.py "$root"
    fi
    tar -czf "publish/$component-linux-amd64-$version.tar.gz" -C "$stage" .
    echo "$stage"
  done
)
```

## 5. 在 x64 Linux 上交叉编译 ARM64

**先保存第 2 节的产物。** 不同架构共用两个仓库各自的 `src/rootfs/`。建议用另一套同级源码目录做交叉编译，或在切回 x64 时重新构建网关和主仓库。不要同时向同一份 `rootfs` 写入多个架构。

用 `devenv.py` 准备的 ARM64 musl 工具链，可以在 x64 上编译网关和节点。下例跳过 Web 重建和扩展工具下载，用于检查 ARM64 程序。

```bash
target=aarch64-unknown-linux-musl
rustup target add "$target"
command -v aarch64-linux-musl-{gcc,g++,ar,ranlib}
(cd ../cyfs-gateway/src && uv run buckyos-build --app=cyfs-gateway --target="$target") &&
  (cd src && BUCKYOS_EXT_TOOLS_SKIP=1 uv run buckyos-build.py \
    --app=buckyos --skip-web --target="$target")
file ../cyfs-gateway/src/rootfs/bin/cyfs-gateway/cyfs_gateway \
     src/rootfs/bin/node-daemon/node_daemon src/rootfs/libexec/buckyos-tool/runtime/deno
```

检查前两个文件是否为 AArch64。`--target` 选择 Rust 编译目标，`--skip-web` 仍会准备 SDK/CLI，构建时要执行的 Deno 通常还是 x86-64，已有的扩展工具也可能属于上一个架构。**不能把这份混合目录直接当作 ARM64 完整包。**

制作与主组件 CI 目标一致的 ARM64 整包时，在 ARM64 Linux 上准备本机 Deno 和 WebSDK，执行第 2 节并将 `target` 设为 `aarch64-unknown-linux-gnu`。构建脚本的 `aarch64` 简写选择 musl，和这里的 GNU 目标不同。确认三个文件均为 AArch64，再按第 4 节打包，准备阶段加 `--rust-target aarch64-unknown-linux-gnu`。两份组件归档的 `--platform` 改为 `arm64-linux`，文件名用 `aarch64`。包脚本的 `--arch arm64` 不能代替编译目标选择。

## 6. 在 x64 Linux 上构建 Windows 开发包

先按[Windows 交叉编译指南](dev-windows-cross-build.md)补齐 Clang、LLVM、NASM 等依赖。首次准备需要联网，请先阅读[微软 Windows SDK 和 Visual C++ 运行库许可](https://go.microsoft.com/fwlink/?LinkId=2086102)，同意后再使用 `--accept-ms-license`。

```bash
uv run src/tools/windows_dev/build.py --prepare --accept-ms-license
uv run src/tools/windows_dev/build.py &&
  (cd windows-dev && sha256sum -c buckyos-lite-x64-dev.zip.sha256)
```

把 ZIP 解压到隔离的 Windows x64 测试机新目录。准备 Visual C++ x64 运行库，原生客户端还需要 WebView2。用命令提示符执行 `check-binaries.cmd` 和 `start-dev.cmd`，保持启动窗口打开。另开窗口执行 `check-running.cmd` 和 `check-http.cmd`。开发 Zone 使用公开测试身份，请勿放入真实数据。

开发包的 Rust 目标是 `x86_64-pc-windows-msvc`。交叉工具链使用 cargo-xwin、Clang/LLD 和微软 SDK/CRT。**实验性部分包括静态 OpenSSL 的自定义构建配置**，它禁用了汇编优化和 OpenSSL 自测。ZIP 校验通过只说明文件与构建时一致，仍要在 Windows 上测试实际功能。

这条路径只产出未签名的 x64 Lite 开发包和模块补丁。Windows 原生安装器、签名、升级、自启动和 WSL 容器测试走 Windows 流程。macOS 应用、安装包、签名和公证走 macOS 流程。正式发布时使用各平台的构建流水线，Linux 主机可以汇总这些产物。

## 7. 复用和清理缓存

| 场景 | 做法 |
| --- | --- |
| 只改了一个 Rust 模块 | `(cd src && uv run buckyos-build.py -s scheduler)`。模块名取自 `src/bucky_project.yaml`，仍会准备 SDK/CLI |
| 只改了 Windows 节点 | `uv run src/tools/windows_dev/build.py --only node_daemon` 生成 `windows-dev/patch-node_daemon.zip`。更新 Rust 或依赖后重新运行 `--prepare` |
| 查看占用 | `du -sh /tmp/rust_build/{buckyos,cyfs-gateway} .win-dev windows-dev`。只检查已构建的目录，Docker 空间用 `docker system df` |
| 清理 Linux 编译缓存 | devkit 默认放在 `/tmp/rust_build/<项目名>/`。核对日志中的 `target_dir`，确认无其他构建共用后，仅移除不再使用的目标架构子目录。`build_aios --reuse-cargo-target` 另用 `$XDG_CACHE_HOME/buckyos/build_aios`，默认在 `~/.cache/` 下 |
| 清理 Windows 缓存 | 默认是仓库下的 `.win-dev/`，设置过 `BUCKYOS_WINDEV_DIR` 时以该路径为准。可以先移除其中的 `target/`、`app-target/`，保留工具链。删除整个缓存后要重新准备，成品 ZIP 默认单独保存在 `windows-dev/` |
| 清理打包目录 | 先把 `$out` 里的安装包移到保留位置，再清理第 4 节创建的专用暂存目录。`src/rootfs/` 包含受 Git 管理的模板，请保留该目录 |

## 对应实现

- 环境与模块构建见 `devenv.py`、`src/buckyos-build.py`、`src/bucky_project.yaml`、`src/tools/build_sdk_tool_distribution.py`、`../buckyos-websdk/package.json` 和 `../cyfs-gateway/src/bucky_project.yaml`。
- 独立守护进程见 `src/tools/package_agent_daemon.py` 和 `.github/scripts/agent_daemon_verify.py`。
- 容器及扩展工具见 `build_aios`、`build_exttool`、`src/tools/prepare_ext_tools.py` 和 `publish/exttool/`。
- 安装包与组件归档见 `make_local_pkg.py`、`src/publish/make_local_deb.py`、`src/publish/make_local_rpm.py`、`.github/scripts/write-install-descriptor.py`、`.github/scripts/verify-staged-updater.py` 和 `../cyfs-gateway/.github/workflows/build-linux.yml`。
- Windows 交叉构建见 `src/tools/windows_dev/build.py`、`src/tools/windows_dev/openssl-build.sh` 和 `src/tools/windows_dev/vm/`。
- 各平台发布目标见 `.github/workflows/build-all.yml`、`.github/workflows/build-linux.yml`、`.github/workflows/build-windows.yml`、`.github/workflows/build-macos.yml` 和 `.github/workflows/agent-daemon.yml`。
