import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { resolveContentHandlers, ShareError, shareTraits, type ContentRegistry, type ShareRequest } from 'buckyos/content'
import { sharedDocuments, shareErrorKey, shareStatus } from '../../src/platform/share.ts'

const share = (items: ShareRequest['items']): ShareRequest => ({ requestId: 'share-1', handlerId: 'share-text', items })
const file = (name: string, mime: string, text = '') => ({ kind: 'file' as const, name, mime, size: text.length, read: async () => new File([text], name, { type: mime }) })

test('what the App declares takes text and text files, not links, pictures or a mix with one', () => {
  const declared = JSON.parse(readFileSync(new URL('../../dapp_meta/app.json', import.meta.url), 'utf8')).content_handlers.find((handler: { intents: object }) => 'share' in handler.intents)
  const registry: ContentRegistry = { schema_version: 1, handlers: { 'text-editor@alice#share-text': { provider: 'app', app_instance_id: 'text-editor@alice', handler_id: declared.handler_id, handler_version: 1, selectors: declared.selectors, intents: declared.intents, enabled: true } } }
  const takes = (...items: Parameters<typeof shareTraits>[0][]) => resolveContentHandlers(registry, { schema_version: 1, defaults: {}, disabled: [] }, items.map(shareTraits), 'share', {}, ['text-editor@alice']).length === 1
  assert.equal(takes({ kind: 'text', text: 'hello' }), true)
  assert.equal(takes(file('a.md', 'text/markdown'), file('b.json', 'application/json')), true)
  assert.equal(takes({ kind: 'link', url: 'https://example.com/' }), false)
  assert.equal(takes(file('a.jpg', 'image/jpeg')), false)
  assert.equal(takes(file('a.md', 'text/markdown'), file('a.jpg', 'image/jpeg')), false)
  assert.equal(takes({ ...file('big.txt', 'text/plain'), size: 20 * 1024 * 1024 }), false)
})

test('each text and file is a document; a file keeps its name', async () => {
  assert.deepEqual(await sharedDocuments(share([{ kind: 'text', text: 'one' }, file('notes.md', 'text/markdown', '# Notes\r\n')])),
    [{ text: 'one' }, { text: '# Notes\n', name: 'notes.md' }])
})

test('an ended share and one that could not be read have their own messages', () => {
  assert.equal(shareErrorKey(new ShareError('expired')), 'shareExpired')
  assert.equal(shareErrorKey(new ShareError('failed')), 'shareFailed')
})

test('a share is done once its documents are saved, canceled when all are closed unsaved', () => {
  assert.equal(shareStatus([undefined]), undefined)
  assert.equal(shareStatus([true, undefined]), undefined)
  assert.equal(shareStatus([true, false]), 'done')
  assert.equal(shareStatus([false]), 'canceled')
})
