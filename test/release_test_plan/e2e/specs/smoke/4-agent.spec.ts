/**
 * SMOKE-4：创建 Agent，问一句天气（cases/smoke.md）。
 *
 * 还没有 Agent 时点桌面的 My Agent 入口，按向导建一个（每一步截图）；然后在 MessageHub 里问一个城市今天的天气。
 * 城市可用 RTP_WEATHER_CITY 换，格式“中文名/英文名”，例如 RTP_WEATHER_CITY=巴黎/Paris。
 */
import { askAgent, ensureAgent, openAgentChat, recordReply } from '../../lib/agent.ts'
import { expect, test } from '../../lib/rt.ts'

const [cityZh, cityEn] = (process.env.RTP_WEATHER_CITY || '东京/Tokyo').split('/')

test('SMOKE-4 创建 Agent，问天气', async ({ rt }) => {
  test.setTimeout(30 * 60_000)
  rt.covers('AI-10', 'AI-11')
  const me = await rt.signIn('owner')

  const agent = await ensureAgent(rt, me)
  await rt.note('Agent', `${agent.name}${agent.did ? `（${agent.did}）` : ''}：${agent.created ? '这次按向导新建' : '已有，直接用'}`)
  if (!agent.created) rt.review('Zone 里已经有 Agent，这次没有走向导：AI-10 的“向导一次走完”看第一次执行时的截图')

  const chat = await openAgentChat(me.page, agent)
  await rt.shot(me.page, 'MessageHub 里和 Agent 的会话')

  const question = `${cityZh}今天的天气怎么样？`
  const answer = await askAgent(chat, question, { timeout: 10 * 60_000 })
  await recordReply(rt, '问天气', question, answer)
  await rt.shot(me.page, 'Agent 的回答', { fullPage: true })

  expect(answer.outcome, `回答没有正常结束：${answer.outcome}`).toBe('answered')
  expect(answer.text.trim().length).toBeGreaterThan(0)
  expect(answer.text, '回答里应当提到所问的城市').toMatch(new RegExp(`${cityZh}${cityEn ? `|${cityEn}` : ''}`, 'i'))
  rt.review('回答的地点和日期是否与问题一致')
  if (!answer.working) rt.review('回答过程中没有截到“在工作”的提示：看计时里的用时，几秒内答完的可以不显示')
})
