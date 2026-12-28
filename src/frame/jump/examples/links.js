import { DEFAULT_JUMP_BASE_URL, formatInvokeUrl, invokeToJump } from '../invoke.js'

const root = DEFAULT_JUMP_BASE_URL

export const examples = {
  save: {
    action: 'file.saveas',
    params: { url: root + '/apple-touch-icon.png', name: 'BuckyOS.png', page_url: root + '/examples/' },
  },
  install: {
    action: 'app.install',
    params: { identifier: 'did:bns:text-editor.buckyos', ref: 'BuckyOS Jump' },
  },
  files: { action: 'app.open', params: { app: 'files' } },
  privacy: { action: 'app.open', params: { app: 'settings', path: '/privacy' } },
  reset: { action: 'owner.reset', params: {} },
}

export function exampleLinks(id, host) {
  const { action, params } = examples[id]
  // Always show the chooser in public demos, even if a browser saved an automatic destination.
  const scheme = formatInvokeUrl(action, host ? params : { ...params, choose: '1' }, host)
  return { scheme, https: invokeToJump(scheme) }
}
