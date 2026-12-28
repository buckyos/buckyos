// deno test --config tests/datamodel/messagehub.deno.json --no-check --allow-read --allow-env tests/datamodel/aiworkspace-zone-identity.test.ts
/// <reference types="vite/client" />
// Who the page speaks for when it was opened without the network: the real SDK session over a stubbed Zone.
import { buckyos, RuntimeType } from 'buckyos'
import { resolveTransport, TransportError, type Transport } from '../../src/app/aiworkspace/api/transport.ts'

function equal(actual: unknown, expected: unknown) {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) throw Error(`Expected ${JSON.stringify(expected)}, received ${JSON.stringify(actual)}`)
}

const HOST = 'aiws-2612a0b3.alice.test'
const alice = { kind: 'account', user_id: 'alice', did: 'did:bns:alice', user_type: 'user', show_name: 'Alice', zone_host: 'alice.test', restricted: true }
const encode = (value: unknown) => btoa(JSON.stringify(value)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
const session = `${encode({ alg: 'none' })}.${encode({ iss: 'verify-hub', sub: 'alice', exp: Math.floor(Date.now() / 1000) + 900 })}.x`

/** The Zone as this page sees it: out of reach, answering for a signed-in browser, or for one without a session. */
let zone: 'down' | 'alice' | 'nobody' = 'down'
/** The credential each call reached the service with. */
let sent: string[] = []

const credential = (token: string | null | undefined) => token === session ? 'session' : token?.startsWith('gt_') ? 'guest' : 'none'

async function answer(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
  if (zone === 'down') throw new TypeError('Failed to fetch')
  const url = String(input)
  if (url.endsWith('/sso_refresh')) {
    return zone === 'alice' ? Response.json({ session_token: session, identity: alice }) : Response.json({ error: 'missing refresh token cookie' }, { status: 401 })
  }
  if (init?.method !== 'POST') {
    sent.push(credential(new Headers(init?.headers).get('Authorization')?.slice('Bearer '.length)))
    return new Response('bytes')
  }
  const { method, sys } = JSON.parse(String(init.body)) as { method: string; sys: [number, string?] }
  sent.push(credential(sys[1]))
  return Response.json({ result: { method }, sys: [sys[0]] })
}

async function withPage(remembered: boolean, run: (transport: Transport) => Promise<void>) {
  const kept = new Map(remembered ? [['buckyos.identity', JSON.stringify(alice)]] : [])
  const storage = { getItem: (key: string) => kept.get(key) ?? null, setItem: (key: string, value: string) => { kept.set(key, value) }, removeItem: (key: string) => { kept.delete(key) } }
  const names = ['window', 'localStorage', 'document', 'fetch'] as const
  const saved = names.map((name) => [name, Object.getOwnPropertyDescriptor(globalThis, name)] as const)
  const location = { host: HOST, hostname: HOST, origin: `https://${HOST}`, protocol: 'https:', pathname: '/w', search: '', href: `https://${HOST}/w` }
  const values = { window: { localStorage: storage, location, fetch: answer }, localStorage: storage, document: { cookie: '' }, fetch: answer }
  for (const name of names) Object.defineProperty(globalThis, name, { configurable: true, writable: true, value: values[name] })
  sent = []
  try {
    await buckyos.initBuckyOS('aiworkspace', { appId: 'aiworkspace', zoneHost: 'alice.test', defaultProtocol: 'https://', runtimeType: RuntimeType.Browser })
    const availability = resolveTransport()
    if (!availability.ok) throw Error(availability.reason)
    await run(availability.transport)
  } finally {
    buckyos.logout(false)
    for (const [name, descriptor] of saved) {
      if (descriptor) Object.defineProperty(globalThis, name, descriptor)
      else delete (globalThis as Record<string, unknown>)[name]
    }
  }
}

async function failure(run: Promise<unknown>): Promise<string> {
  try { await run } catch (error) { return error instanceof TransportError ? error.kind : String(error) }
  return 'answered'
}

Deno.test('a page opened without the network sends its account session once the Zone answers', () => withPage(true, async (transport) => {
  zone = 'down'
  equal(await transport.principal(), 'alice')
  equal([await transport.isGuest(), await transport.restricted()], [false, true])
  equal(await failure(transport.call('ws.get_info', {})), 'network')
  equal(await failure(transport.download('asset/a')), 'network')
  equal(await failure(transport.channelToken()), 'network')
  zone = 'alice'
  equal(await transport.call('ws.get_info', {}), { method: 'ws.get_info' })
  await transport.download('asset/a')
  equal(credential(await transport.channelToken()), 'session')
  equal(sent, ['session', 'session'])
}))

Deno.test('a visitor stays a guest, with or without the network, and so does a browser that was signed out', async () => {
  for (const [remembered, start] of [[false, 'down'], [false, 'nobody'], [true, 'nobody']] as const) {
    zone = start
    await withPage(remembered, async (transport) => {
      equal(await transport.principal(), null)
      equal([await transport.isGuest(), await transport.restricted()], [true, false])
      zone = 'nobody'
      await transport.call('ws.get_info', {})
      equal(credential(await transport.channelToken()), 'guest')
      equal(sent, ['guest'])
    })
  }
})
