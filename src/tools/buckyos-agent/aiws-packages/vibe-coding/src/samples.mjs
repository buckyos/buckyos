import { orderKeys } from './workflow.mjs'

const github = 'https://github.com/buckyos/'

export const repos = [
  ['os', { 仓库: 'os', 'GitHub URL': github + 'buckyos', 目标分支: 'main', '主 Issue': true }],
  ['sdk', { 仓库: 'sdk', 'GitHub URL': github + 'buckyos-websdk', 目标分支: 'main', '主 Issue': false }],
]

export const inbox = [
  ['issue112', { 标题: '断网后保留远程编译任务', 'Issue 地址': github + 'buckyos/issues/112', 仓库: 'os', 编号: 112, 正文: '断网几十秒后，正在跑的远程编译就没了。希望任务在设备上继续跑完。', 'GitHub 状态': 'open', '仓库 ID': 'sample', 处理: '待整理' }],
]

export const notes = [
  ['disconnect', '断网后能自动重试编译吗？', 'magnet', '#cceee5', 'need1'],
  ['recover', '能按任务 ID 导出上次编译的日志吗？', 'sticky', '#e5e0ff', 'need3'],
  ['permission', '撤销授权时，远程交互也要立即停下。', 'tape', '#ffedaf', 'need4'],
  ['more', '手机上也想看上次的执行报告。', 'pin', '#ffddca'],
]

export const needs = [
  {
    id: 'need1',
    code: 'DEV-072',
    title: '弱网下保持远程编译',
    owner: 'LZC',
    stage: '开发中',
    sources: [['disconnect-data', '断网后重试编译']],
    body: '工作站收到编译命令后，即使管理连接中断，任务仍能运行到结束或超时。\n### 验收条件\n- 断网 30 秒，正在运行的命令不中止\n- 重连取回原任务的状态和输出，不重新执行\n- 主动撤权仍然取消任务',
    plan: [
      { 任务: '断网后保留已接收的命令', 仓库: 'os', 分支: 'fix/agent-reconnect', 状态: 'done', 执行状态: '已确认' },
      { 任务: '按原任务 ID 恢复状态与输出', 仓库: 'sdk', 分支: 'fix/task-resume', 开发环境: 'Windows', 执行状态: '已准备' },
    ],
  },
  {
    id: 'need2',
    code: 'DEV-071',
    title: '工作区增量同步',
    owner: '阿泽',
    stage: '开发中',
    body: '仅传输新提交，重连后从最近一次确认点继续。\n### 验收条件\n- 离线编辑 10 分钟后重连，只上传这段时间的改动',
    plan: [
      { 任务: '确认接口和验收条件', 仓库: 'os', 分支: 'feat/delta-sync-spec', 状态: 'done', 执行状态: '已确认' },
      { 任务: '从最近一次确认点继续', 仓库: 'os', 分支: 'feat/delta-sync', 执行状态: '待确认', 摘要: '已按确认点续传，补了断线用例。等你确认。' },
    ],
  },
  {
    id: 'need3',
    code: 'DEV-074',
    title: '按任务 ID 导出远程日志',
    owner: '小夏',
    stage: '需求文档',
    sources: [['recover-data', '导出上次编译的日志']],
    body: '从任务详情导出编译日志，保留时间戳和退出码。\n### 验收条件\n- 已经结束的任务也可以导出\n- 导出不会重新触发编译',
    plan: [],
  },
  {
    id: 'need4',
    code: 'DEV-075',
    title: '撤权时终止交互会话',
    owner: '',
    stage: '需求文档',
    sources: [['permission-data', '撤权时停下远程交互']],
    body: '用户主动撤权后立即停止远程交互，保留审计记录。\n### 验收条件\n- 撤权后发送的键鼠指令全部被拒绝',
    plan: [],
  },
]

export const planRows = needs.flatMap(({ id, plan }) => plan.map((row, i) => [id + 't' + (i + 1), { 需求: id, 状态: 'todo', 基线: 'a'.repeat(40), ...row, 顺序: orderKeys(id, plan.length)[i] }]))

export const pulls = [
  ['pull1', { 编号: 'PR #946', 标题: '画布首屏加载优化', 仓库: 'os', 分支: 'perf/aiws-canvas', 检查: '通过', 作者: 'mia', 'PR 号': 946, 来源: github + 'buckyos/pull/946' }],
  ['pull2', { 编号: 'PR #84', 标题: '修复断线重试', 仓库: 'sdk', 分支: 'fix/retry', 检查: '进行中', 作者: 'chenyu', 'PR 号': 84, 来源: github + 'buckyos-websdk/pull/84' }],
].map(([id, row]) => [id, { ...row, 类型: 'PR', 阶段: '待 Review', 目标分支: 'main', 提交: '', 已审提交: '', '仓库 ID': 'sample', 标识: 'sample-' + id }])
