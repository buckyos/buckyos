# 测试用例

本目录是 [发布前测试计划](../README.md) 的测试用例：当前实现下，每条计划项具体怎么做、怎么检查、留什么证据。

计划项是产品的承诺，用例是当前实现下的做法（计划 §2）。实现变了、步骤走不通了，改这里的用例，不改计划。

## 1. 目录

| 文件 | 内容 |
| --- | --- |
| [smoke.md](smoke.md) | 平台冒烟集（计划 §6.3），每个 Zone 装好后先跑 |
| [ins.md](ins.md) | 安装、激活、账号、覆盖安装、迁移、日常运行（INS） |
| [ai.md](ai.md) | AICC、Personal Agent、企业级功能（AI-01～AI-17、AI-40～AI-42） |
| [ai-ext.md](ai-ext.md) | Computer Use、Agent 浏览器、AI 语音（AI-20～AI-23、AI-30～AI-32、AI-50～AI-53） |
| [msg.md](msg.md) | MessageHub（MSG） |
| [ws.md](ws.md) | AI Workspace（WS） |
| [file.md](file.md) | 文件管理和 Preview（FILE） |
| [sys.md](sys.md) | 用户、联系人、应用管理（SYS） |
| [sso.md](sso.md) | 跨 Zone 登录（SSO） |
| [hs.md](hs.md) | HomeStation（HS） |
| [journeys.md](journeys.md) | 用户旅程（J），大多交给 Agent 按用户目标执行 |

其它：

| 位置 | 内容 |
| --- | --- |
| [../e2e/](../e2e/) | 脚本用例（Playwright），对装好的 Zone 做黑盒测试 |
| [../samples/](../samples/) | 样本集（计划 §5.4）的清单和生成脚本 |
| [../tools/rtp.py](../tools/rtp.py) | 冻结版本、检查用例覆盖、建执行记录、出报告 |

## 2. 用例的写法

每个用例是一个三级标题加固定的几个字段：

```markdown
### FILE-01.1 上传、下载 S-BIG

- 验证：FILE-01、FILE-02
- 方式：脚本（e2e/specs/file.spec.ts）
- 环境：全平台、手机
- 前置：账号 owner；样本 S-BIG

步骤：

1. ……

检查：

- ……

证据：……
```

| 字段 | 写什么 |
| --- | --- |
| 编号 | `<计划项>.<序号>`，例如 `FILE-01.1`。平台冒烟集是 `SMOKE-<步>`。编号不复用 |
| 验证 | 这个用例给哪些计划项提供结论，第一个是它的主项。只带到计时或部分标准的也写上 |
| 方式 | `脚本`：`e2e/specs/` 里标题以编号开头的测试；`人工`：执行的人照步骤做；`Agent`：把用户目标交给 Agent 执行，它照“检查”留证据；`脚本+人工`：脚本做步骤、留证据，人看证据下结论 |
| 环境 | 计划项“范围”在这个用例上的取值（计划 §6.2），不写就是 Z1、桌面浏览器 |
| 前置 | 账号（角色见 §4）、样本、要先做完的用例 |
| 步骤 | 用户的动作。界面上的字按中文界面写，加「」 |
| 检查 | 对着计划项的通过标准逐条写怎么看 |
| 证据 | 要留下的截图、录屏、文件、计时 |

只能人看才能下结论的（版式是否与原件一致、声音像不像、回答对不对），检查里写清楚看什么，方式写 `脚本+人工` 或 `人工`。

**测试内容的语言。** 用例文档是中文的，但发出去的提问、消息、起的名字、样本里的文字（测试内容）英文为主、中文为辅、部分日文，分配见 [../environment.md](../environment.md) §2.8：

- 用例里「」或引号中要发出去的话照原文发；写成中文、日文的是有意的。
- 每个 Zone 都要做的提问（SMOKE-4、AI-11.1）按这个 Zone 分到的内容语言问：Z3 中文，Z5 日文，其余英文。
- 界面语言是账号的设置。步骤里的界面文字按中文界面写，英文界面对照着找。脚本只认英文界面：账号的界面语言不是英文时，脚本记 NOT_RUN 并提示先改成 English。

## 3. 执行

开始前按 [../environment.md](../environment.md) 备好机器、账号、凭据和样本。

### 3.1 一次执行的目录

每个被测版本一个目录 `runs/<CI 运行编号>/`（不进仓库，按计划 §10 归档）：

```
runs/<run>/
  freeze.json       被测版本：rtp.py freeze 写入
  manual.md         逐个用例 × 环境的执行记录：rtp.py init-run 生成，执行的人填写
  auto/             脚本用例的结论：e2e 的报告器写入
  artifacts/        脚本用例的截图、录屏、trace
  evidence/         人工和 Agent 用例的证据，按用例编号分目录
  report.md         rtp.py report 生成的报告
```

### 3.2 步骤

```bash
cd test/release_test_plan
# 1. 选版和冻结（计划 §4 步骤 1）
python3 tools/rtp.py freeze --run 20261202-172819 --commit buckyos=<sha> --commit cyfs-gateway=<sha> --commit BuckyOSApp=<sha> --installer <安装包目录或文件>...
# 2. 准备环境：样本是否齐全
python3 tools/rtp.py samples --dir <样本目录>
# 3. 建执行记录
python3 tools/rtp.py init-run --run 20261202-172819
# 4. 脚本用例（每个 Zone、每种访问端各跑一次）
cd e2e && pnpm install
RTP_ZONE=Z1 pnpm exec playwright test --project=chrome
RTP_ZONE=Z1 pnpm exec playwright test --project=android specs/smoke/
# 5. 人工和 Agent 用例：照用例做，结果填进 runs/<run>/manual.md
# 6. 出报告
python3 tools/rtp.py report --run 20261202-172819
```

`rtp.py check` 检查每条启用的计划项都有用例、用例引用的计划项都存在、脚本用例都在文档里有记录。改了用例或计划以后跑一次。

### 3.3 结论怎么来

- 脚本用例：通过记 PASS；失败记 FAIL；带待复核标注的记 REVIEW，由人看证据后在 `manual.md` 里给出结论；缺账号、缺样本跳过的记 NOT_RUN。执行的人确认失败是环境原因（外部网站、网络抖动）的，在 `manual.md` 里改成 INCONCLUSIVE 并写明原因。
- `manual.md` 里同一用例、同一环境的记录覆盖脚本的结论。
- 一条计划项的结论取它所有用例、所有环境里最差的：FAIL、INCONCLUSIVE、NOT_RUN、PASS 依次变好（计划 §2）。范围要求的环境没有记录的，算 NOT_RUN。

### 3.4 环境的写法

结果里的“环境”用下面的写法，`rtp.py` 据此核对范围是否覆盖：

| 范围 | 环境写法 |
| --- | --- |
| 不写 | `Z1` |
| 全平台 | `Z1` … `Z5` 各一条 |
| 双链路 | `Z1`、`Z2`，访问端在外网 |
| 双 Zone | `Z1→Z2`、`Z2→Z1`：箭头前是发起的一方 |
| 手机 | `手机`（在外网电脑浏览器的手机视口里执行，计划 §5.2） |
| 指定代号 | 代号本身 |
| 其它设备 | `被控电脑-Windows`、`被控电脑-macOS`、`迁移目标机`、`干净的 Linux 机器` |

## 4. 账号

脚本和人工用例用同一套角色，账号和密码写在 `e2e/release.env.json`（格式见 `e2e/release.env.example.json`，不进仓库）：

| 角色 | 说明 |
| --- | --- |
| owner | Zone 的所有者 |
| user1、user2 | 普通用户 |
| limited | 受限用户 |

跨 Zone 的用例里，`Z1.owner` 指 Z1 的所有者。Telegram、Google、AI Provider 的凭据写在同一个文件的 `extra` 里。

## 5. 用例产生的数据

脚本用例建的文件、群、工作区等，名字都带 `rtp` 加时间的标记，执行完不自动删除，作为证据留到报告归档。下一轮执行前不需要清理。
