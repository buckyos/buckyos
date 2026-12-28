BuckyOS Lite 开发测试包（Windows x64）

用于隔离的开发 VM。使用公共开发身份和测试配置，勿接入生产环境或放入真实数据。
需要 Microsoft Visual C++ x64 运行库。桌面客户端另需 WebView2 Runtime。
解压到新的本地短路径，例如 C:\buckyos-dev，避免与其他节点共用端口。

在该目录的命令提示符中依次执行
1. check-binaries.cmd    检查 Windows 程序能否加载，打印版本和升级器身份。
2. start-dev.cmd         首次用随包的 Deno 创建 Lite 开发配置，前台启动节点。保持这个窗口打开。
3. check-running.cmd     另开命令提示符，在节点启动后检查本目录的进程和本机端口。若服务正在启动，稍后再查。
4. check-http.cmd        通过本机回环地址和 test.buckyos.io 检查桌面、应用列表及两个公开 API。需要 Windows curl.exe。
5. start-app.cmd         构建时包含 BuckyOSApp 才有此脚本，可按需启动桌面客户端。

未注册系统服务、开机启动项或计划任务。首次启动后请保留当前路径。
替换程序前请退出客户端、停止测试节点并确认其子进程已退出。
patch-*.zip 只包含变更模块，解压覆盖到已有测试目录。完整包建议解压到新目录。
命令窗口和 logs 目录可用于排查错误。不要把运行后的目录重新分发给他人。
