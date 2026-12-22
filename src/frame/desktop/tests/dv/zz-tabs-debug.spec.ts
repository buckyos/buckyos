import { createHash, randomBytes } from 'node:crypto'
import { expect, request as playwrightRequest, test, type Page } from '@playwright/test'

const origin = 'https://test.buckyos.io'
const admin = 'devtest'
const adminPassword = 'bucky2025'
const userId = `dvdesk${randomBytes(6).toString('hex')}`
const userPassword = `Dv-${randomBytes(12).toString('hex')}!`
const hash = (user: string, password: string, nonce?: number) => {
  const stored = createHash('sha256').update(`${password}${user}.buckyos`, 'utf8').digest('base64')
  return nonce === undefined ? stored : createHash('sha256').update(`${stored}${nonce}`, 'utf8').digest('base64')
}

test('tabs debug', async ({ browser }) => {
  test.setTimeout(180_000)
  const api = await playwrightRequest.newContext({ ignoreHTTPSErrors: true })
  const rpc = async (service: string, method: string, params: Record<string, unknown>, token?: string) => {
    const seq = Date.now()
    const response = await api.post(`${origin}/kapi/${service}`, { data: { method, params, sys: token ? [seq, token] : [seq] } })
    return (await response.json() as { result: Record<string, unknown> }).result
  }
  const sudo = async () => {
    const nonce = Date.now() + 1
    return String((await rpc('verify-hub', 'sudo_by_password', { username: admin, password: hash(admin, adminPassword, nonce), target: { kind: 'system', service_id: 'control-panel' }, aud: 'system-config', login_nonce: nonce })).session_token)
  }
  await rpc('control-panel', 'user.create', { user_id: userId, show_name: userId, password_hash: hash(userId, userPassword) }, await sudo())
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, ignoreHTTPSErrors: true, locale: 'en-US' })
  const log: string[] = []
  const t0 = Date.now()
  const watch = (page: Page, label: string) => {
    page.on('request', (request) => {
      if (request.method() !== 'POST' || !request.url().endsWith('/api/desktop')) return
      const body = JSON.parse(request.postData() ?? '{}') as { action?: string; session_id?: string; state_key?: string; if_revision?: string; value?: { desktop?: Array<{ id: string; x?: number; y?: number }> } }
      if (!body.action?.startsWith('state.') || body.session_id !== 'pc') return
      const cells = body.value?.desktop?.filter((item) => /MessageHub|Files/.test(item.id)).map((item) => `${item.id[0]}${item.x},${item.y}`).join(' ') ?? ''
      const line = `${Date.now() - t0}ms ${label} ${body.action} ${body.state_key} if=${body.if_revision ?? '-'} ${cells}`
      void request.response().then(async (response) => {
        const data = await response?.json().catch(() => null) as { data?: { revision?: string } } | null
        log.push(`${line} -> ${response?.status()} rev=${data?.data?.revision}`)
      })
    })
  }
  const tabA = await context.newPage()
  watch(tabA, 'A')
  await tabA.goto(`${origin}/`)
  await tabA.getByLabel('Username', { exact: true }).fill(userId)
  await tabA.getByLabel('Password', { exact: true }).fill(userPassword)
  await tabA.getByRole('button', { name: 'Sign In', exact: true }).click()
  await expect(tabA.getByTestId('desktop-app-messagehub')).toBeVisible({ timeout: 30_000 })
  const tabB = await context.newPage()
  watch(tabB, 'B')
  await tabB.goto(`${origin}/`)
  await expect(tabB.getByTestId('desktop-app-messagehub')).toBeVisible({ timeout: 30_000 })
  await tabA.waitForTimeout(1500)
  const drag = async (page: Page, app: string, to: { x: number; y: number }) => {
    const box = (await page.getByTestId(`desktop-app-${app}`).boundingBox())!
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
    await page.mouse.down()
    await page.mouse.move(to.x, to.y, { steps: 12 })
    await page.mouse.up()
  }
  const mh = (await tabA.getByTestId('desktop-app-messagehub').boundingBox())!
  const net = (await tabA.getByTestId('desktop-app-my-network').boundingBox())!
  const users = (await tabA.getByTestId('desktop-app-users-agents').boundingBox())!
  log.push(`${Date.now() - t0}ms -- A moves messagehub`)
  await drag(tabA, 'messagehub', { x: net.x + net.width / 2, y: users.y + users.height / 2 })
  await tabA.waitForTimeout(2500)
  log.push(`${Date.now() - t0}ms -- B moves files`)
  await drag(tabB, 'files', { x: mh.x + mh.width / 2, y: mh.y + mh.height / 2 })
  await tabB.waitForTimeout(4000)
  console.log(log.join('\n'))
  await context.close()
  await rpc('control-panel', 'user.delete', { user_id: userId }, await sudo())
  await api.dispose()
})
