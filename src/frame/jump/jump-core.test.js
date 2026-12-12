import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { plan, writePreference } from './jump-core.js'
import { jumpToInvoke, invokeToJump, invokeToZoneUrl, parseInvokeUrl, DEFAULT_JUMP_BASE_URL as base } from './invoke.js'

const vectors = JSON.parse(readFileSync(new URL('../../../../buckyos-websdk/tests/invoke_vectors.json', import.meta.url)))
test('shared protocol vectors', () => {
  for (const [jump, raw, page] of vectors.valid) {
    assert.equal(jumpToInvoke(jump), raw)
    assert.equal(invokeToJump(raw), jump)
    assert.equal(invokeToZoneUrl(raw, 'alice.web3.buckyos.ai'), page)
  }
  for (const raw of vectors.invalid) {
    if (raw.startsWith('https:')) assert.throws(() => jumpToInvoke(raw))
    else assert.equal(parseInvokeUrl(raw), undefined)
  }
})
test('only a previous choice can bind a public link automatically', () => {
  let value
  const storage = { getItem: () => value, setItem: (_, v) => { value = v }, removeItem: () => { value = null } }
  const uri = base + '/go/app.install#v=1&identifier=notes&zone=bob.example'
  assert.equal(plan(uri, storage, base).host, undefined)
  writePreference(storage, 'alice.example', 'client')
  const view = plan(uri, storage, base)
  assert.equal(view.then, 'client')
  assert.equal(view.bind(view.host).qr, 'https://jump.alice.example/go/app.install#v=1&identifier=notes')
  assert.equal(plan(uri + '&choose=1', storage, base).then, 'ask')
  assert.equal(plan('https://jump.bob.example/go/owner.reset#v=1', storage, base).host, 'bob.example')
  writePreference(storage, '', 'ask')
  assert.equal(plan(base + '/', storage, base).preference, null)
})
