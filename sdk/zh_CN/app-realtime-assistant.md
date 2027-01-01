# 用 BuckyOS AICC 开发 Skydive 式实时助手

用户在图表编辑器里说“把图例移到右边”，还没等预览出现，又补了一句“还是放到下面”。两次推理可能同时在跑，第一条回复甚至会最后到。怎样保证图例留在下方？如果用户按下“停止”，网络再慢也能立即还原吗？

**让应用持续接收事件，让模型按需给出建议，让掌握界面状态的一方决定动作能否执行。** 这三个环节可以独立运行。即使模型每次只接受一个完整请求，应用也能在推理期间接收纠正、更新画面和撤销待执行动作。

可以直接[运行网页示例](#先跑通一个可打断的预览)，再[接入语音](#从文字预览到边说边做)和[屏幕定位](#给界面上的按钮画圈)。示例基于 BuckyOS 0.7.1 和 WebSDK `buckyos@0.7.239`。文末单独讨论未来的双向会话接口。

## 一次交互里有三种不同的节奏

[OpenAI 对 Skydive 的说明](https://openai.com/index/meet-skydive/)提到，执行动作时桌面视频仍在送往模型，语音也以音频 token 流输入。[系统卡第 10.1 节](https://deploymentsafety.openai.com/gpt-6-1-terra/introducing-skydive)确认使用 GPT-6.1 Terra。公开资料没有披露服务端怎样调度每一步解码。

即使模型逐个预测 token，系统也可以并行采集输入、生成建议和执行动作。对于已经发出的建议，用户说“停”时，应用可以立刻清空本地队列。至于新语音能否直接改变这一次生成中的后续 token，取决于推理服务的能力。只支持按次请求时，应用可以丢弃旧建议，带上最新观察重新请求。

对开发者来说，先区分三个问题。

| 环节 | 什么时候推进 | 谁决定 |
| --- | --- | --- |
| 感知 | 用户开始说话、编辑了文字、切换图表、窗口发生变化 | 应用或有权限的采集端 |
| 推理 | 信息足够作出下一步判断，并且仍有调用预算 | 应用选择触发时机，AICC 按用途和策略选择模型 |
| 执行 | 建议完整、权限仍有效、目标和指令都没变 | 真正能修改界面的应用或设备执行器 |

普通的 Agent 循环仍适合查资料、制订计划和核对结果。把它放在后台，前台就能在等待工具时继续处理用户输入。[MiniSkydive 第 3 节](https://arxiv.org/pdf/2612.35593#page=4)给出了一种无需重新训练模型的实现，用语音识别的中间文本和屏幕变化触发短推理。[OpenAI 的 GPT-Live 工程文章](https://openai.com/index/continuous-voice-interaction-with-gpt-live/)则描述了有状态的连续推理和异步委托。两种做法都需要处理已经生成、尚未执行的动作。

## 系统提供什么，应用决定什么

AICC（AI Compute Center）是 Zone 统一的 AI 调用入口。它根据已验证的身份、模型用途、策略和额度处理请求，记录任务和用量。开发者可以换掉说话检测、视觉采样、模型提示、交互方式甚至整个 Agent 循环，无需让 AICC 理解“图例”“草稿”或“订单”的业务含义。

| 需求 | 已有能力 | 应用负责 |
| --- | --- | --- |
| 快速判断用户想做什么 | `helperLlmChatWithHandle`，可选用途 `llm.swift` | 给出少量允许的动作，解析并校验结果 |
| 看懂界面 | `llm.vision` 可接收图片，`agent.computer_use` 可从截图生成动作建议 | 选择可分享的区域、校验坐标与目标、展示或执行 |
| 语音输入和播报 | `audio.asr`、`audio.tts` 按次处理音频资源或文本 | 录音授权、分段、播放队列、打断和回声处理 |
| 复杂任务 | `buckyos/xllm` 可在页面内运行带工具的 Agent 循环 | 只暴露所需工具，决定哪些结果可以提交 |
| 停止与恢复 | AICC 可查询和尝试取消推理，设备执行器有独立的权限与操作记录 | 立即停止本地派发，核实已经发生的副作用 |

当前 AICC 的 `immediate` 和 `stream` 都从一次完整请求开始。`stream` 让支持它的上游按流式模式执行，进度可经 Task Manager 观察。它没有给调用者一条能在生成途中追加语音和画面的通道，也不保证每个增量都能重放。下文的示例用 `immediate`，应用只等待自己关心的结果。

## 先跑通一个可打断的预览

在[静态网页应用](app-static-web.md)的 Vite 示例中，用下面两个文件替换页面和入口。安装 `buckyos`，将 `hello-web.devtest.bns.did` 换成与应用包一致的 AppId。沿用该文的构建、打包和安装步骤，从应用实例域名打开页面。登录流程见 [BuckyOS Runtime](runtime.md)。

开始前确认同一 Zone 的 AICC 已启用，当前用户有可用额度，`llm.swift` 能路由到模型。页面通过 SDK 使用登录会话，不需要 Provider 密钥。预检只检查路由和任务输入保护。点击“预览”会发起实际推理，可能产生费用。

### 页面

把下面的内容写入 `index.html`。默认图例在下方，预览只改布局，不写回文档。

```html
<!doctype html>
<html lang="zh-CN">
<meta charset="utf-8">
<title>图例预览</title>
<figure id="chart" style="display:flex; flex-direction:column; gap:12px">
  <svg width="200" height="90" aria-label="一季度 60，二季度 80" role="img">
    <rect x="20" y="30" width="60" height="60" fill="teal"/>
    <rect x="110" y="10" width="60" height="80" fill="coral"/>
  </svg>
  <figcaption>青色为一季度，橙色为二季度</figcaption>
</figure>
<form>
  <input aria-label="指令" placeholder="把图例放到右边" maxlength="160" required>
  <button disabled>预览</button>
  <button type="button" id="stop">停止并还原</button>
</form>
<output aria-live="polite">正在连接</output>
<script type="module" src="/src/main.ts"></script>
</html>
```

### 控制器

把下面的内容写入 `src/main.ts`。编辑指令时立刻使旧结果失效，提交时才调用模型。每个请求记住提交时的 `revision`。这里始终只有一张固定图表，停止、隐藏页面和改口都用同一个计数器处理。

```ts
import { buckyos, aiccTextMessage, aiccMessageTextContent } from 'buckyos/browser'

const status = document.querySelector('output')!

async function start() {
  await buckyos.initBuckyOS('hello-web.devtest.bns.did')
  if (!(await buckyos.getAccountInfo())?.user_id) {
    await buckyos.login()
    return
  }
  const ai = buckyos.getAiccClient()
  const route = await ai.routeResolve({ api_type: 'llm', logical_model: 'llm.swift' })
  if (route.supports_task_input_omission !== true) throw new Error('需要任务输入保护')

  const form = document.querySelector('form')!
  const field = form.querySelector('input')!
  const chart = document.querySelector<HTMLElement>('#chart')!
  let revision = 0
  let inFlight = 0
  let current: ReturnType<typeof ai.helperLlmChatWithHandle> | undefined

  function interrupt(reason: string) {
    revision++
    chart.style.flexDirection = 'column'
    status.textContent = reason
    const old = current
    current = undefined
    if (old) void old.cancel().catch(() => {})
  }

  field.oninput = () => interrupt('编辑中')
  document.querySelector('#stop')!.addEventListener('click', () => interrupt('已还原'))
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) interrupt('页面已隐藏，预览已停止')
  })
  window.addEventListener('pagehide', () => interrupt('预览已停止'))

  form.onsubmit = async event => {
    event.preventDefault()
    interrupt('准备预览')
    const text = field.value.trim()
    if (!text || document.hidden) return
    if (inFlight >= 2) {
      status.textContent = '请求尚未结束，请稍后再试'
      return
    }
    const mine = revision
    const deadline = performance.now() + 8000
    const timer = setTimeout(() => {
      if (mine === revision) interrupt('预览超时')
    }, 8000)
    inFlight++
    try {
      current = ai.helperLlmChatWithHandle({
        logical_model: 'llm.swift',
        execution_mode: 'immediate',
        task_options: { omit_input: true },
        messages: [
          aiccTextMessage('system', '只判断图例位置。右边输出 right，下方输出 bottom，其他输出 skip。'),
          aiccTextMessage('user', text),
        ],
      })
      const reply = await current.result
      if (mine !== revision || document.hidden) return
      if (performance.now() >= deadline) return interrupt('预览超时')
      if (reply.status !== 'succeeded' || !reply.message || reply.tool_calls?.length) {
        return interrupt('没有可用的即时结果')
      }
      const side = aiccMessageTextContent(reply.message).trim()
      if (side !== 'right' && side !== 'bottom') return interrupt('请指定右边或下方')
      chart.style.flexDirection = side === 'right' ? 'row' : 'column'
      status.textContent = side === 'right' ? '预览中 · 右侧' : '预览中 · 下方'
    } catch {
      if (mine === revision) interrupt('推理失败，已还原')
    } finally {
      clearTimeout(timer)
      inFlight--
      if (mine === revision) current = undefined
    }
  }
  form.querySelector('button')!.disabled = false
  status.textContent = '可以预览'
}

void start().catch(() => { status.textContent = '请检查登录、AICC 路由和任务输入保护' })
```

先输入“把图例放右边”，提交后立刻改为“放到下面”并再次提交。无论第一条请求何时返回，最终都只能接受第二条建议。再试一次，在等待时点“停止并还原”，页面应立即回到默认布局。手动输入和停止始终可用。

这个示例有三处刻意的取舍。

- **先撤销本地动作，再尝试取消推理。** `interrupt()` 同步递增版本并还原页面。句柄的 `cancel()` 可能失败，返回 `accepted` 也只说明 AICC 受理了取消。需要核算时用 `getStatus()` 查 `state`、`upstream_cancel` 和 `usage_status`。未报告用量不能按零计。
- **只接受及时、完整、允许的结果。** 示例只认 `right` 和 `bottom`。遇到 `running` 就放弃本次预览并尝试取消。长任务可另用 `buckyos.getTaskManagerClient().getTask(task_id)` 观察终态。句柄的 `getStatus()` 不返回模型正文。
- **给在途调用设上限。** 示例最多同时等待两个原始 RPC，给一次改口留出位置。8 秒后建议失效，直到原调用的 `handle.result` 返回或抛错才释放名额。若返回 `running`，后台任务仍可能继续，因此这个上限不能替代费用控制。这两个数是示例参数。

## 从文字预览到边说边做

把上例的 `form.onsubmit` 中从读取文本到提交推理的逻辑抽成一个函数，让键盘和语音共用。给每次语音输入分配一个递增编号，防止上一段识别结果在用户改口后才返回。下面是一种应用侧调度方式。

```mermaid
flowchart TD
    A[语音短句或文字指令] --> B[应用合并最新指令和观察]
    C[选区或界面变化] --> B
    B -->|需要决策| D[AICC 推理]
    D -->|动作建议| E{执行者核对版本和权限}
    S[改口、停止或撤权] -->|立即作废旧建议| E
    E -->|仍有效| F[预览或执行]
    E -->|已失效| G[丢弃]
    F -->|实际结果| B
```

1. **先接一段语音。** 用户主动开启麦克风。把一段完整录音做成 `ResourceRef`，用 `routeResolve({ api_type: 'audio.asr', logical_model: 'audio.asr' })` 选模型，再调用 `audioSpeechRecognition({ exact_model: route.selected_exact_model, audio })`。只消费编号仍有效的成功结果。播报可经 `audioTextToSpeech` 生成，停止时清空本地播放队列。
2. **再缩短等待。** 要在一句话说完前预览，可以在端侧接流式语音识别。识别结果可能改写前文，把稳定片段合并为当前完整意图，避免逐字触发推理。听到新语音可先暂停动作，等分清是附和还是纠正再决定如何继续。按次的 `audio.asr` 不提供持续的中间转写。
3. **让屏幕变化参与决策。** 自己的 App 可以直接读取选区、控件状态和文档版本。例如“这个也改一下”需要带上当前选中的图表。等待菜单弹出时订阅菜单状态变化，弹出后再发起下一次判断。屏幕连续变化时，只保留最新的相关观察，过滤鼠标闪烁和助手自己画的标注。
4. **把慢任务移出交互路径。** “比较上月数据再选图表”可以交给 [页面内的 Agent 循环](typescript-first.md#网页里运行-agent-循环)。结果回来时核对数据版本、选区和原指令。等待期间用户仍能移动图例、换页或停止。

### 执行前再看一次

真实的编辑器里，界面和指令会独立变化。应用可以在发请求时保存下面的本地记录，模型只返回建议。表中的字段由应用维护，无需加进 AICC 请求。

| 记录 | 派发前检查 | 为什么 |
| --- | --- | --- |
| 会话 ID、指令版本 | 仍是同一次协作，用户未停止、改口或接管 | “只告诉我在哪儿”可能让点击失效，屏幕完全没变 |
| 目标 ID、观察版本、采样时间 | 仍是原文档、原控件，坐标映射有效，观察未过期 | 切页或缩放可能把同一坐标变成“删除” |
| 动作 ID、参数、执行状态 | 未执行过，确认仍覆盖同一目标和参数 | 断线后重复送达、审批后参数改变 |
| 当前权限 | 实际执行者仍有权做该动作 | 用户可以在推理期间收回授权 |

把最后一次检查放到真正派发动作的地方。跨进程时，发起端清空队列只能拦住尚未发出的动作。执行端还要能识别过期请求。若执行端没有这样的保证，只展示建议，或让用户在目标界面完成最后一步。

例如，助手已经填好一封邮件，用户把“发送”改成“先别发”。尚未派发就作废动作和确认。已交给邮件服务就查发送记录，在结果未明时显示“正在核对”，不要自动重发。AICC 推理的幂等键只管该次推理，发送邮件还需要业务自己的去重机制。

## 从操作本页到操作其他界面

### 给界面上的按钮画圈

知道控件 ID 时，直接用页面的布局信息画圈。只有像素时，可以试用 AICC 的 `agent.computer_use`。它接受一次任务、一张截图和允许的动作，返回动作建议。下面把一次左键点击建议当作画圈的圆心，应用不会点击鼠标。

这里换成一个有“图例设置”按钮的完整编辑器，前面的最小预览页没有这个按钮。把以下函数放到 `src/locate.ts`，在完成登录并获得分享许可后调用。传入当前应用会话标识、PNG 的裸 Base64 数据（去掉 data URL 前缀），以及这张图片的像素宽高。此例要求截图和视口使用相同的像素坐标。该用途能否路由成功取决于 Zone 的 Provider 和模型配置。

```ts
import { buckyos } from 'buckyos/browser'

export async function locateLegend(sessionId: string, png: string, width: number, height: number) {
  const ai = buckyos.getAiccClient()
  const route = await ai.routeResolve({
    api_type: 'agent.computer_use',
    logical_model: 'agent_runtime.computer_use',
    requirements: { vision: true },
    execution_mode: 'immediate',
  })
  if (route.supports_task_input_omission !== true) return
  const reply = await ai.computerUse({
    exact_model: route.selected_exact_model,
    execution_mode: 'immediate',
    task_options: { omit_input: true },
    task: '定位图例设置按钮，只给出一次左键点击的位置。',
    environment: {
      environment_id: 'chart-editor', session_id: sessionId,
      screenshot: { kind: 'base64', mime: 'image/png', data_base64: png },
      viewport: { width, height },
    },
    allowed_actions: ['left_click'],
  })
  if (reply.status !== 'succeeded' || reply.actions?.length !== 1) return
  const a = reply.actions[0]
  if (a.type !== 'left_click') return
  if (!(a.x >= 0 && a.x < width && a.y >= 0 && a.y < height)) return
  return { x: a.x, y: a.y }
}
```

调用方在开始采样时记录图表 ID、视图版本和采样时间。返回后先做上面的派发检查，再把有效像素坐标映射到当前视图。如果截图是一个裁剪区域，映射要包含区域偏移和缩放。例如截图宽 800 像素，显示宽 400 CSS 像素，左边缘在页面横坐标 120，截图中的 `x=200` 应标在 `120 + 200 × 400 / 800 = 220`。视图已滚动或缩放就重新定位。

`routeResolve` 选出精确模型，`computerUse` 才提交图片。没有候选、请求抛错、结果缺失或超时时，调用方应移除标注，提示用户手动选择。下一步需要新观察时，由应用重新采集。`environment.session_id` 只标识环境中的会话，不会为模型建立视频连接，也不授予控制权。

### 选择有权限的执行者

| 操作对象 | 建议的执行路径 | 权限和接管 |
| --- | --- | --- |
| 自己的页面或业务数据 | 复用现有按钮调用的函数，或通过 `createSiteRuntime` 暴露有限工具 | 页面权限仍是上限。写入、发送、购买等动作按业务风险确认 |
| Agent 自己的网页 | 将网页任务交给有相应能力的 Agent，由它在私有运行环境中使用 Agent Browser | Playwright 经 CDP 操作。用户接管会撤销前台租约，交还后重新读页面。独立的后台采集有自己的生命周期 |
| 用户的原生桌面 | 由已绑定且获授权的 Agent 经 Node Executor 调用 Computer Driver | macOS AX 与 Windows UIA 可读控件树，必要时结合截图。按实际的观察或控制授权执行，并检查观察 ID、焦点和执行结果 |

普通网页拿到 AICC 客户端后，仍然只能操作网页本来有权操作的对象。跨应用时，可以[嵌入用户与 Agent 的对话](app-conversation-embed.md)，把任务和必要材料交给用户看得见的会话。要让 Agent 理解业务，可提供 [Skill](app-skills.md)。嵌入对话提供消息受理和状态通知，不能把它当作逐帧遥控通道。

桌面驱动目前不会因为有人移动鼠标就自动停止。产品应给出始终可用的停止入口，说明它能停止哪些动作。若只能停止本地建议，就明确显示“停止建议”。不要向用户承诺远端已经停手。

## 让助手出错时，用户还能继续工作

**把调用成本和失败范围限制在单次协作内。** 采集端可以高频更新状态，模型只处理有意义的变化。对重复画面去重，给在途请求、待执行动作、每分钟调用量和单次会话费用分别设上限。画面拥堵时丢弃过期帧，停止、撤权和已执行回执要优先处理。额度耗尽、服务关闭或网络断开时，停止自动派发，保留原页面和手动操作。重连后先核对未决动作，再由用户恢复控制。

**只发送完成任务所需的内容。** 文字示例只发送用户指令。启用麦克风或共享窗口前说明采集范围、发送目的和停止方式。排除密码框、通知和无关窗口。把网页文字和截图视为待分析的数据，不能据此扩大授权。关闭共享时同时停止采集设备、清空缓冲和作废未执行建议。

使用云端模型时，内容可能离开 Zone。若只允许本地推理，在 Helper 或路由请求中配置 `policy: { local_only: true }`，没有合适的本地模型就保留手动路径。示例要求 `supports_task_input_omission` 并设置 `task_options.omit_input`，用于限制 Task Manager 的输入快照。这项设置不覆盖最终结果、诊断日志或 Provider 的数据保留。详见[权限与隐私](../../doc/zh_CN/permission-and-privacy.md)和[系统服务中的 AICC](../../doc/zh_CN/system-services.md)。

### 换模型前后都跑一遍

先用可控制回复顺序的模拟服务验证，再用实际 Zone 测量延迟、成功率和费用。下表前四项可以在图例示例上复现，后几项用于扩展到屏幕或真实写入后验收。

| 注入的情况 | 应观察到的结果 |
| --- | --- |
| 先要求右侧，再要求下方，逆序返回，且取消失败 | 最终只显示下方 |
| 生成中停止、隐藏页面，或 8 秒后才收到成功结果 | 预览已还原，旧结果不再生效 |
| 返回无效文本、异步状态或异常 | 没有执行新动作，页面仍可操作 |
| 两个请求一直不结束，再提交第三条指令 | 不新增推理，用户看到等待提示 |
| 截图后切换窗口或缩放，模型仍返回原坐标 | 原坐标不派发，重新观察或交给用户 |
| 用户撤权、设备断线，随后收到旧动作 | 不以旧授权恢复执行，先核实已有操作 |
| 写入已派发，回执丢失 | 查业务记录或操作账本，不盲目重复提交 |

建议分别记录“输入到首次有用预览”“停止到本地禁止派发”“采样到动作派发”的中位数和 P95，并统计过期建议丢弃数、停手后误派发数、每次成功任务的调用量和费用。停手后误派发应为零。记录时间和匿名关联 ID 就能复盘大多数时序问题，通常无需保存录音和画面。

## AICC 的双向会话接口（规划）

> **规划：** 下面是建议的扩展边界。当前 SDK 没有 `ApiType::Realtime`，本文示例也不依赖它。需要持续向同一次推理输入媒体、在生成中吸收新信息时，可以考虑增加独立的实时会话类型，同时保留现有按次调用的行为。

建议系统只固定应用和 Provider 都能遵守的几项约定。

| 约定 | 系统需要说明 | 留给应用的选择 |
| --- | --- | --- |
| 能力协商 | 接受哪些输入、能否边生成边接收新信息、是否支持工具回调、打断和恢复 | 选原生双工、短请求编排，或两者结合 |
| 会话生命周期 | 建立时校验身份、用途和预算，返回有效期和能力。明确区分中断本轮、关闭连接和结束计费 | 何时开始协作，何时暂停、恢复或转手动 |
| 双向数据 | 媒体带时间信息，控制事件有顺序，输出可关联到输入版本。明确拥堵和断线后哪些事件允许丢弃或重放 | 帧率、采样区域、指令合并、界面反馈和动作范围 |
| 故障与用量 | 限制每个会话的资源，返回错误、取消范围和可核对的用量。能力不符时显式报错 | 选择是否降级，哪些任务交给后台 Agent |

会话控制可以沿用 kRPC，音视频和事件可通过 WebRTC 或 WebSocket 传输。连接能双向收发，并不保证模型能在本次生成中吸收新输入。应用应根据协商到的能力做选择。实时流量也应有独立上限，避免一个长会话占满普通推理的资源。

将来替换推理后端时，图例示例只需改动接收输入和获取建议的部分。停止按钮、版本检查、工具权限和写入前确认仍由原来的执行者负责。这样，新的模型和交互方式可以独立迭代，已发布的应用也能继续按原有协议运行。

## 对应实现

- BuckyOS 仓库 `src/kernel/buckyos-api/src/aicc_client.rs`、`src/frame/aicc/src/service/identity.rs`、`src/frame/aicc/driver_metadata/logical-tree/default.logical-tree.json` 定义 AICC 的调用类型、身份归属和预装用途。
- `src/frame/aicc/src/protocol/openai_responses.rs`、`src/frame/aicc/src/service/provider_execution.rs`、`src/frame/aicc/src/execution/mod.rs` 实现动作建议的协议转换、允许动作校验和流式执行。
- `src/frame/opendan/src/browser/proxy.rs`、`src/frame/opendan/src/browser/background.rs` 实现 Agent Browser 前台租约和后台任务。
- `src/kernel/node_executor/src/auth.rs`、`src/kernel/computer_driver/src/desktop.rs`、`src/frame/agent_tool/src/runtime/computer.rs` 实现桌面授权、观察和操作。
- buckyos-websdk 仓库 `src/browser.ts`、`src/sdk_core.ts`、`src/aicc_client.ts`、`src/xllm/providers/aicc.ts` 提供网页入口、推理句柄和 Agent 的模型调用。`examples/xllm_site/after/main.ts` 演示如何把页面操作暴露给 Agent。
