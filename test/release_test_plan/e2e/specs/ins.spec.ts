/**
 * 安装、激活和账号里能由脚本核对的部分（cases/ins.md）：
 * - INS-01.4 设置里显示的是被测版本（全平台）
 * - INS-06.1、INS-07.2、INS-08.2 从外网打开 Zone，证书有效，域名是该用的那一种（各自的 Zone）
 * - INS-20.1 激活用的账号在「用户与 Agent」里是所有者（Z1、Z2、Z3、Z5）
 *
 * 只对计划里该做这一项的 Zone 生成测试；RTP_ZONE 不是 Z1～Z5（例如 LOCAL）时全部生成，用来调试用例。
 * S-OLD 的核对在 s-old.spec.ts。
 */
import type { Page } from '@playwright/test'
import { hostOf, zone, zoneKey } from '../lib/env.ts'
import { expectedVersion, readVersion, versionProblem, versionText } from '../lib/ins.ts'
import { appRoot, identityOf } from '../lib/msg.ts'
import { expect, openApp, test, type Rt } from '../lib/rt.ts'

const planned = /^Z[1-5]$/.test(zoneKey)
const on = (...zones: string[]) => !planned || zones.includes(zoneKey)

/** SN 二级域名的父域：正式 SN（计划 §12） */
const SN_PARENT = '.web3.buckyos.ai'
const DAY_MS = 86_400_000

test('INS-01.4 设置里显示的是被测版本', async ({ rt }) => {
  const me = await rt.signIn('owner')
  const shown = await readVersion(me.page)
  await rt.shot(me.page, '设置里的版本号')
  await rt.note('设置里显示的版本', versionText(shown))
  const expected = expectedVersion()
  if (!expected) {
    rt.review('没有被测版本号（freeze.json 的 version 或 RTP_VERSION）：人看截图，核对和冻结的安装包是同一个版本')
    return
  }
  expect(versionProblem(shown, expected)).toBeNull()
})

/**
 * 没登录的浏览器打开 Zone 的入口和一个子域名（share.<域名>，分享链接用它），读浏览器拿到的证书：
 * 能打开就说明证书链可信（正式 Zone 不忽略证书错误）；再看证书覆盖这个名字、还有 7 天以上有效期。
 */
async function checkCertificate(rt: Rt, expectSnDomain: boolean) {
  const host = hostOf()
  if (zone.insecure) rt.review(`release.env.json 里 ${zoneKey} 的 insecure 是 true，证书错误被忽略了，这次结果不能当作证书有效`)
  if (expectSnDomain) expect(host.endsWith(SN_PARENT), `${host} 不是 SN 二级域名`).toBe(true)
  else expect(host.endsWith(SN_PARENT), `${host} 是 SN 二级域名，不是自有域名`).toBe(false)
  const context = await rt.newContext()
  let page: Page | undefined
  const seen: string[] = []
  for (const url of [`${zone.url}/`, `https://share.${host}/`]) {
    // 每个地址一个新标签页：入口页加载后会自己跳到登录页，同一个标签页里接着打开下一个地址会被这次跳转打断（ERR_ABORTED）
    page = await context.newPage()
    const response = await page.goto(url)
    expect(response, `${url} 没有响应`).toBeTruthy()
    const details = await response!.securityDetails()
    if (!details) {
      rt.review(`浏览器没有给出 ${url} 的证书信息：人在浏览器地址栏里看证书的签发者和有效期`)
      continue
    }
    seen.push(`${url}\n  subject: ${details.subjectName}\n  issuer: ${details.issuer}\n  valid: ${new Date((details.validFrom ?? 0) * 1000).toISOString()} ~ ${new Date((details.validTo ?? 0) * 1000).toISOString()}\n  protocol: ${details.protocol}`)
    expect((details.validTo ?? 0) * 1000 - Date.now(), `${url} 的证书 7 天内到期`).toBeGreaterThan(7 * DAY_MS)
  }
  await rt.note('证书', seen.join('\n'))
  await rt.shot(page!, '外网打开的入口')
}

if (on('Z1', 'Z3', 'Z5')) {
  test('INS-06.1 SN 二级域名：外网打开，证书有效', async ({ rt }) => {
    await checkCertificate(rt, true)
  })
}

if (on('Z2')) {
  test('INS-07.2 自有域名 + 公网 IP：外网打开，证书有效', async ({ rt }) => {
    await checkCertificate(rt, false)
  })
}

if (on('Z4')) {
  test('INS-08.2 自有域名 + SN 中转：外网打开，证书有效', async ({ rt }) => {
    await checkCertificate(rt, false)
  })
}

if (on('Z1', 'Z2', 'Z3', 'Z5')) {
  test('INS-20.1 激活用的账号是 Zone 的所有者', async ({ rt }) => {
    const me = await rt.signIn('owner')
    const id = await identityOf(me)
    await openApp(me.page, 'users-agents')
    const root = await appRoot(me.page, 'users-agents')
    const self = root.getByRole('button').filter({ has: me.page.getByText(id.name, { exact: true }) }).first()
    await expect(self).toBeVisible({ timeout: 60_000 })
    await self.click()
    const main = root.getByRole('main').last()
    await expect(main.getByRole('heading', { name: id.name, exact: true })).toBeVisible({ timeout: 30_000 })
    await expect(main.getByText('Owner', { exact: true }).first(), `${me.account.user} 不是所有者`).toBeVisible()
    await rt.shot(me.page, '所有者')
    await rt.note('所有者', `登录名 ${me.account.user}，显示名 ${id.name}，DID ${id.did}`)
  })
}
