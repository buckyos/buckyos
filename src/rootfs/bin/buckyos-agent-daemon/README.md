# BuckyOS Agent Daemon

`buckyos_agent_daemon` 是独立的 Linux/macOS/Windows 当前用户执行端，复用 Node Executor 的命令、文件和操作账本。macOS 桌面功能要求 macOS 14 或更新版本；Windows 使用当前登录用户桌面中的 Win32 截图和输入，API 最低要求为 Windows 10 1703（build 15063），Windows 10/11 各版本仍需实机验证。

```sh
buckyos_agent_daemon run --url-stdin
buckyos_agent_daemon doctor --json
buckyos_agent_daemon stop --executor <executor_id>
buckyos_agent_daemon pause --executor <executor_id>
buckyos_agent_daemon resume --executor <executor_id>
```

接入 URL 由控制面 Settings → Cluster Manager → Nodes/Devices 签发。桌面截图/输入需单独授权，默认禁用。默认前台运行，退出即下线，不安装启动项，不读取完整 Node 身份，也不监听 3184。Linux UI 固定为 `unsupported`。

macOS 请在当前登录用户的终端运行，不使用 sudo。系统设置 → 隐私与安全性中为实际运行进程/启动宿主授予屏幕录制和辅助功能权限；用 `doctor --json` 检查当前进程是否就绪。输入与截图在 daemon 同一进程内完成，没有另一个后台 helper 身份。打包产物尚未经过 Developer ID 签名或公证，移动或更新二进制后应重新核验权限。

Windows 在当前用户的 PowerShell 终端解压 ZIP 并运行 `./buckyos_agent_daemon.exe run --url-stdin`。不支持 Session 0 服务；提升权限不能替代交互会话，也不授予跨用户或安全桌面访问。命令后端优先使用 PATH 中的 PowerShell 7，否则使用系统 Windows PowerShell，不需要 Bash。用 `./buckyos_agent_daemon.exe doctor --json` 检查会话和桌面是否就绪；锁屏、安全桌面、切换用户或无法验证前台目标时不发送输入。Windows 当前仅支持主显示器的 visual/auto 观察、click、Unicode type、keypress、按行 scroll 和 delay 等待；semantic/hybrid、drag、像素滚动不支持。未完成真实 Agent 桌面任务验收。

`pause`/`resume` 提交本地控制请求；在线时，`status --json` 的 `instances[].capabilities.ui.state` 通常在下一次心跳（约 5 秒）反映 `paused`。请求已提交不是原动作取消确认；查询原操作确认执行事实。恢复后旧观察无效，必须重新观察。Ctrl-C、stop、控制面撤销 URL 都可停止接入。

Windows 动作检测到人工键鼠接管时自动暂停，需用户在本机 `resume` 并重新观察。进程崩溃后若无法恢复 Unicode 输入的释放记录，`resume` 会继续保持 dirty 和暂停，需用户介入；不保证所有未知输入都能自动恢复，不删除协调文件或重放原动作来绕过。

Windows 输入监视线程出现心跳断档后会持续禁用桌面能力，休眠、调试暂停或长时间调度停顿也可能触发。此时 `resume` 无法恢复，需停止并重启 daemon，重新检查 readiness 并观察；查询原操作，不重放未知输入。详细阈值与限制见 Agent Daemon 协议文档。

Windows 数据默认保存在 `%LOCALAPPDATA%\buckyos-agent-daemon`；macOS 使用 `~/Library/Application Support/buckyos-agent-daemon`；Linux 使用 `$XDG_DATA_HOME/buckyos-agent-daemon` 或 `~/.local/share/buckyos-agent-daemon`。可用全局 `--data-dir` 覆盖；更新保留其中 `ledger/` 以查询原操作，不重放 unknown/partial 动作。

## 可选的 AIWS 设备作业

独立 daemon 的下载包和 `uv run buckyos-build.py --agent-daemon` 只提供执行端。接收 AIWS 设备作业还需安装同平台的 BuckyOS Tool。普通 Zone 服务命令无需设备。

1. 从可信的同版本 BuckyOS 安装介质取得整个 `libexec/buckyos-tool/` 目录。也可在目标平台的源码树 `src/` 下运行 `uv run buckyos-build.py --skip-web`，使用生成的 `rootfs/libexec/buckyos-tool/`。目录中应有 `distribution.json`、`runtime/deno`（Windows 为 `deno.exe`）、`cli/deno.json`、`cli/runtime/` 下的 `aiws_job.ts`、`aiws_device.ts`、`aiws_project.ts` 和 `aiws_sandbox.ts`。一并保留清单列出的所有文件。
2. 将完整目录安装到 `$BUCKYOS_ROOT/libexec/buckyos-tool/`，放在作业目录外，限制为只有安装管理员能修改。不要用符号链接替代分发文件。独立部署可在启动进程的环境中设置绝对路径 `BUCKYOS_ROOT`，默认在 Linux、macOS 使用 `/opt/buckyos`，Windows 使用 `C:\buckyos`。升级后重启 daemon。启动时核对清单中各文件和 Deno 的 SHA-256，缺失或不匹配会关闭 `aiws_job`，运行前发现文件变化也会拒绝启动。清单只能核对完整性，安装者仍需验证分发来源。
3. 在授予指定 Agent 的执行配置中显式加入 `aiws_job`，保留 `open_stream`、`describe`、`query` 和 `cancel`。此通道无需 `exec`。在该配置的 `env` 中列出 `AIWS_WORKSPACES`（工作区 ID）和 `AIWS_REPOS`（如 `acme/app,acme/sdk`），每项用逗号分隔，不支持通配符。用非管理员专用账号运行，确保首个 `workdir_roots` 已存在且属于该账号。设备入口只在该根目录的 `.buckyos-aiws/` 中处理作业和产物。工作区主人还需在 AIWS 中将具体命令和资源绑定到相同的设备、配置和账号。
4. 独立 daemon 的开发、验证和测试作业只允许手动触发。请准备无法访问凭据的隔离环境，在配置的 `env` 中设置 `AIWS_ISOLATED=1` 并在绑定中选择隔离环境。这个标记只声明管理员已完成隔离。使用本机 OOD 的内置执行器时，工作区向导另支持通过不同的托管配置共用普通账号。共用身份时，代码可访问该身份的文件和凭据，请只运行可信代码。
5. 跨设备传送产物时，把文件操作限制在专用工作目录。源端额外需要 `stat` 和 `read`，接收端需要 `mkdir`、`write`、`stat`、`rename` 和 `remove`。仅查询 GitHub 状态的配置无需这些文件权限。

### Vibe Coding 的项目目录

在 Linux 开发设备上为 `coding.project@1` 准备 Git、Codex 或 Claude Code，以及可用的用户和挂载命名空间、`unshare`、`mount`、`setpriv` 和 `chroot`。准备 BuckyOS 项目还需要 Python 3。项目入口从工作区主人核准的产品主仓提交加载，使用可执行的 `.aiws/prepare`，在隔离环境中运行。无需在每台设备预装产品脚本。保持 GitHub 凭据在 GitHub 设备上，开发设备通过已授权仓库的 Git bundle 获取对象。

首次运行前检查工作目录所在磁盘已挂载。为每个工作区保留原执行账号、`workdir_roots` 首项、其下的 `.buckyos-aiws/workspaces/`、目录标记和账号主目录下的 `.buckyos-aiws-storage/`。更换 Agent 时重新核对设备分配、仓库范围和工作区命令授权。设备重启后若提示存储不可用，先恢复原磁盘和标记，切勿创建空目录、删除标记或移动工作树。换机前先核对未提交改动和未回传的提交。

本机 OOD 另将受管根登记到节点设置。管理员通过“逐条管理命令 → 核对节点授权”确认 0.1.22 的旧根，保留原授权。撤销授权后保留目录登记。备份时保留原执行账号的 `.buckyos-aiws-roots-v1/` 和受管根内的 `.buckyos-aiws/.mount-…`。预览发现新依赖时先核对参与的仓库，按资源确认增加节点权限，再保存工作区授权并重新发布相应宏。

## 下载

GitHub Actions 为 Linux x86_64（静态 musl）/ARM64、macOS Apple silicon/Intel、Windows x64/ARM64 构建 release 包。稳定链接（始终指向最新版本）：

- 列表与校验：<https://github.com/buckyos/buckyos/releases/tag/agent-daemon-latest>（`latest.json` 列出当前版本与每个 target 的 SHA-256）
- 归档：`https://github.com/buckyos/buckyos/releases/download/agent-daemon-latest/buckyos-agent-daemon-<target>.tar.gz`（Windows 为 `.zip`），`<target>` 取 `x86_64-unknown-linux-musl`、`aarch64-unknown-linux-gnu`、`aarch64-apple-darwin`、`x86_64-apple-darwin`、`x86_64-pc-windows-msvc`、`aarch64-pc-windows-msvc`
- 固定版本：`https://github.com/buckyos/buckyos/releases/download/agent-daemon-v<version>/buckyos-agent-daemon-<version>-<target>.tar.gz`

`<version>` 为从实际二进制提取的 BuckyOS 包版本 `<src/VERSION>+build<YYMMDD>`，例如 `0.7.0+build261026`；归档、`manifest.json` 和 `latest.json` 使用同一版本。`--version`、`doctor` 和 `status` 报告包含 channel 等信息的完整运行时版本。同一基础版本在同一编译日重建不会自动递增，已发布的固定版本不会覆盖。

Linux 可用启动脚本自动下载、校验并前台运行；脚本不把 URL 写入文件，`--url-stdin` 让接入 URL 不进入命令行：

```sh
curl -fsSLO https://github.com/buckyos/buckyos/releases/download/agent-daemon-latest/start-buckyos-agent-daemon.sh
sh start-buckyos-agent-daemon.sh run --url-stdin
sh start-buckyos-agent-daemon.sh --download-only   # 只下载到 ~/.cache/buckyos-agent-daemon
```

`BUCKYOS_AGENT_VERSION` 固定版本，`BUCKYOS_AGENT_RELEASE_URL` 指向私有 HTTPS 镜像目录。归档内 `service.sh` 可把 daemon 安装为显式的 systemd user service（`service.sh install --binary FILE --sha256 HASH --url-file FILE`，另有 `upgrade`/`stop`/`uninstall`），崩溃后 5 秒自动重启，URL 到期或撤销（退出码 3）不重启；stop 和 upgrade 会取消 daemon 正在执行的命令，但保留经它启动的 tmux、`nohup` 任务。脚本不启用 lingering，退出登录后服务随用户会话结束，要一直运行就执行 `loginctl enable-linger`。macOS 与 Windows 解压归档后直接运行。所有产物仅有 SHA-256 校验，没有代码签名或公证。

在仓库根执行 `uv run src/tools/package_agent_daemon.py --target x86_64-pc-windows-msvc --output dist/agent-daemon` 打包 Windows ZIP；ARM64 target 为 `aarch64-pc-windows-msvc`，需对应 MSVC/Windows SDK 与 Rust target。macOS 使用 `--target aarch64-apple-darwin`（Intel 为 `x86_64-apple-darwin`），输出 tar.gz。核对归档 `.sha256` 与 `manifest.json` 内二进制摘要后解压运行。构建与完整协议见 [Agent Daemon](https://github.com/buckyos/buckyos/blob/main/design/arch/agent_daemon.md)。SDK 的 `ExecutorCommandStream.computer` 可使用桌面协议；草案中的 `buckyos computer` CLI 和 `--present` 模型图片桥接尚未交付。

Windows 独立打包入口默认静态链接 MSVC CRT，清单中的 `requirements.windows_crt` 为 `static`。普通 Cargo 开发构建默认使用动态 CRT，需目标架构的 Microsoft Visual C++ v14 Redistributable；VC runtime DLL 并非 Windows 自带。使用 `--binary` 打包已有 `.exe` 时不会核验其运行库依赖，清单标为 `prebuilt_unverified` 并列出 VC++ v14 runtime 要求，由调用者核对并提供预构建产物所需运行环境。
