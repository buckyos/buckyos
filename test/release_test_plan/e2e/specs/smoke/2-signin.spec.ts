/**
 * SMOKE-2：在外网的另一台设备上登录，看到桌面（cases/smoke.md）。SMOKE-7 重启后重跑的也是它。
 */
import { expect, test } from '../../lib/rt.ts'

test('SMOKE-2 从外网登录，看到桌面', async ({ rt }) => {
  rt.covers('J-01')
  const started = Date.now()
  const me = await rt.signIn('owner')
  rt.timing('登录到看见桌面', Date.now() - started)
  expect(new URL(me.page.url()).protocol).toBe('https:')
  if (rt.isPhone) await expect(me.page.getByTestId('mobile-taskbar')).toBeAttached()
  else await expect(me.page.getByTestId('desktop-taskbar')).toBeAttached()
  await rt.shot(me.page, '桌面')
})
