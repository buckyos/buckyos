/* The BuckyOS client as the host of a system page, for the content it hands over (`frame.init.share`, `frame.share`). */

import type { Page } from '@playwright/test'

type Json = Record<string, unknown>

/** The page as a window of the client, opened for `share`. */
export async function openedInClient(page: Page, share?: Json) {
  await page.addInitScript((share) => {
    const handlers: Array<(message: unknown) => void> = []
    const sent: Array<{ type: string; payload: unknown }> = []
    const post = (message: Record<string, unknown>) => handlers.forEach((handler) => handler({ protocol: 'buckyos.app-frame', version: 1, ...message }))
    Object.assign(window, {
      __frame: { sent, share: (next: unknown) => post({ type: 'frame.share', id: crypto.randomUUID(), payload: { share: next } }) },
      BuckyApi: {
        env: { container: 'mobile-app', formFactor: 'mobile', platform: 'android', clientVersion: '1.0.0', capabilities: ['app.open'] },
        on: (event: string, handler: (message: unknown) => void) => { if (event === 'frame.message') handlers.push(handler); return () => {} },
        call: async (name: string, payload: { type: string; payload: Record<string, unknown> }) => {
          if (name !== 'frame.post') throw Object.assign(new Error(name), { code: 'unsupported' })
          sent.push(payload)
          if (payload.type === 'frame.hello') setTimeout(() => post({ type: 'frame.init', payload: { nonce: payload.payload.nonce, windowId: 'zone|aiworkspace|', formFactor: 'desktop', theme: { mode: 'light' }, locale: 'zh-CN', shellCapabilities: ['app.open', 'beforeClose', 'back', 'share'], presentation: 'window', container: 'mobile-app', ...(share ? { share } : {}) } }), 0)
          return null
        },
      },
    })
  }, share)
}

/** What the page told the client about the shares it got. */
export const shareResults = (page: Page) => page.evaluate(() => (window as unknown as { __frame: { sent: { type: string; payload: unknown }[] } }).__frame.sent.filter((message) => message.type === 'share.result').map((message) => message.payload))

/** Another share for the page while it is open. */
export const sendShare = (page: Page, share: Json) => page.evaluate((share) => (window as unknown as { __frame: { share: (next: unknown) => void } }).__frame.share(share), share)
