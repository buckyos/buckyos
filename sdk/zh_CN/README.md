# BuckyOS 开发者文档

[English](../README.md) | **简体中文** | [Français](../fr/README.md)

这里是给第三方开发者的文档：怎么搭开发环境、怎么在 BuckyOS 上开发和发布应用。文章与当前实现一致；尚未实现的内容写在标为“规划”的段落里。

BuckyOS 本身是怎么设计的，见[架构设计](../../doc/zh_CN/README.md)。

## Hello BuckyOS

| 文章 | 内容 |
| --- | --- |
| [快速了解 BuckyOS](buckyos-in-brief.md) | 对开发者来说，BuckyOS 和“部署到云上”有什么不同 |
| [搭建开发环境](dev-environment.md) | 准备一个能装应用的 Zone、CLI 和 SDK；从源码构建 BuckyOS |
| [在 Linux 上构建 BuckyOS 全部产物](dev-linux-build.md) | 构建和验证 Linux 节点、镜像、扩展工具、安装包和 Windows 开发包，了解跨平台限制 |
| [在 Linux 上交叉编译 Windows 开发包](dev-windows-cross-build.md) | 用 Linux 构建 Windows x64 Lite，在 Windows 测试机上验证 |
| [BuckyOS Runtime](runtime.md) | 应用怎么拿到身份、登录、找到并调用系统服务 |
| [优先使用 TypeScript 进行开发](typescript-first.md) | 为什么推荐 TypeScript，怎么开始 |

## 应用类型

| 文章 | 内容 |
| --- | --- |
| [App 类型：应该开发哪一种](app-types.md) | 六种应用类型的对比和选择 |
| [AiWorkspace 扩展](app-aiws-extension.md) | 给 AiWorkspace 写控件 |
| [前端宏](app-aiws-ui-macros.md) | 让 AiWorkspace 里的按钮读页面、弹窗问参数、启动后台宏 |
| [开发工作区模板](app-aiws-template.md) | 把工作区做成模板：直接保存、带自定义控件、当作 App 开发和升级 |
| [静态网页应用](app-static-web.md) | 只有前端的应用 |
| [脚本应用](app-script-host.md) | 由系统的脚本宿主运行的应用 |
| [移植已有应用](app-port-existing.md) | 把已有的服务端程序打包成 BuckyOS 应用 |
| [自托管群扩展](app-self-host-group.md) | 给自托管群写扩展 |
| [Skills](app-skills.md) | 给 Agent 写、打包、安装 skill |

## 应用能用的系统能力

| 文章 | 内容 |
| --- | --- |
| [用 AICC 开发 Skydive 式实时助手](app-realtime-assistant.md) | 用普通模型调用实现可打断的页面预览，接入语音和屏幕定位，处理迟到的动作和人工接管 |
| [在应用里嵌入和 Agent 的对话](app-conversation-embed.md) | 在自己的页面里嵌入系统的会话界面 |
| [给用户发通知](app-notify.md) | 应用怎么给用户发通知、用户在哪里看到 |
| [可复用的能力：开发应用](../../doc/zh_CN/reuse-for-apps.md) | 对照表：常见的需求用 SDK 的哪个接口或哪个系统服务。写通用功能之前先查 |

## 企业版与运维

| 文章 | 内容 |
| --- | --- |
| [BuckyOS 企业版](enterprise/README.md) | 企业版是什么，和其他版本的区别 |
| [企业部署指南](enterprise/deploy.md) | 安装、激活、加节点、升级 |
| [DNS 服务商接入](enterprise/dns-providers/README.md) | 用 DNS API 激活时，各家服务商的 token 怎么申请 |
| [自备证书](enterprise/custom-cert.md) | 使用自己购买的证书 |
| [路径与端口](enterprise/paths-and-ports.md) | 运行时目录和服务端口 |
| [关键数据与备份恢复](enterprise/backup-and-key-data.md) | 哪些数据要备份，怎么恢复 |

## 参考

- SDK 各模块的参考手册暂时在 buckyos-websdk 仓库：[doc/modules](https://github.com/buckyos/buckyos-websdk/tree/main/doc/modules)。
- [术语表](../../doc/zh_CN/glossary.md)
