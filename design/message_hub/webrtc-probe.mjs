import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createSocket } from 'node:dgram'
import { once } from 'node:events'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { setTimeout as wait } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'

const src = fileURLToPath(new URL('../../src/', import.meta.url))
const { chromium } = createRequire(join(src, 'frame/desktop/package.json'))('@playwright/test')
const binary = join(src, 'target/debug', process.platform === 'win32' ? 'aiworkspace.exe' : 'aiworkspace')
const { commits } = JSON.parse(await readFile(join(src, 'frame/aiworkspace/fixtures/presentation/commits.json'), 'utf8'))
const addr = '127.0.0.1'
const actors = ['alice', 'bob', 'carol']
const delays = { X: [10, 15, 140], Y: [50, 60, 70], Z: [31, 42, null] }
const cleanup = []

async function fixture() {
  const dir = await mkdtemp(join(tmpdir(), 'messagehub-rtc-'))
  cleanup.push(() => rm(dir, { recursive: true, force: true }))
  const auth = join(dir, 'tokens.json')
  const tokens = Object.fromEntries(actors.map(principal => ['test-' + principal, { principal }]))
  await writeFile(auth, JSON.stringify({ tokens }))
  const server = createServer().listen(0, addr)
  await once(server, 'listening')
  const listen = addr + ':' + server.address().port
  await new Promise(resolve => server.close(resolve))
  const child = spawn(binary, ['--listen', listen, '--auth-file', auth, '--data-dir', join(dir, 'data'), '--log-level', 'warn'], {
    env: { ...process.env, AIWS_MEDIA_HOSTS: addr, AIWS_MEDIA_PORT: '0' },
    stdio: ['ignore', 'ignore', 'inherit']
  })
  cleanup.push(async () => {
    if (child.pid && child.exitCode === null && child.signalCode === null) {
      const done = once(child, 'exit')
      child.kill()
      await done
    }
  })
  await once(child, 'spawn')
  const url = 'http://' + listen + '/kapi/aiworkspace'
  for (let i = 0; ; i++) {
    assert.ok(i < 200 && child.exitCode === null, 'AIWorkspace did not start')
    if (await fetch(url + '/healthz', { signal: AbortSignal.timeout(500) }).then(r => r.ok, () => false)) break
    await wait(40)
  }
  async function rpc(method, params, actor = actors[0]) {
    const res = await fetch(url, {
      method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ method, params, sys: [1, 'test-' + actor] }),
      signal: AbortSignal.timeout(10000)
    })
    const body = await res.json()
    assert.ok(res.ok && !body.error && !body.result?.error, method + ' failed')
    return body.result
  }
  const { workspace_id, epoch } = await rpc('ws.create', { title: 'RTC probe' })
  for (const [i, { operations }] of commits.entries()) {
    const c = await rpc('doc.commit', { workspace_id, epoch, protocol_version: '1.0', idempotency_key: 'rtc/' + i, operations })
    assert.equal(c.status, 'accepted')
  }
  const { session: { session_id } } = await rpc('session.create', { workspace_id, path_id: 'path-intro' })
  const { invite } = await rpc('session.invite', { session_id, kind: 'at' })
  for (const actor of actors.slice(1)) {
    const result = await rpc('session.join', { session_id, link: invite.token }, actor)
    assert.ok(result.ok)
  }
  await rpc('session.start', { session_id })
  return async (actor, sdp) => {
    const answer = await rpc('session.rtc', { session_id, op: 'offer', sdp, send: false }, actor)
    assert.equal(answer.send, false)
    return answer.sdp
  }
}

async function delayedAnswer(answer, delay) {
  const candidate = /^(a=candidate:\S+ 1 udp \d+ 127\.0\.0\.1 )(\d+) typ host/im
  assert.equal(answer.match(/^a=candidate:/gm)?.length, 1)
  const match = answer.match(candidate)
  assert.ok(match, 'expected a single localhost UDP candidate')
  const hostPort = Number(match[2])
  const proxy = createSocket('udp4')
  proxy.bind(0, addr)
  await once(proxy, 'listening')
  let peerPort
  let closed = false
  cleanup.push(() => { closed = true; proxy.close() })
  proxy.on('message', (packet, from) => {
    if (delay === null || from.address !== addr) return
    if (from.port !== hostPort) peerPort ??= from.port
    if (!peerPort || (from.port !== peerPort && from.port !== hostPort)) return
    const port = from.port === hostPort ? peerPort : hostPort
    setTimeout(() => { if (!closed) proxy.send(packet, port, addr) }, delay / 2)
  })
  return answer.replace(candidate, (_, prefix) => prefix + proxy.address().port + ' typ host')
}

async function measure(browser, actor, index, hosts) {
  const page = await browser.newPage()
  await page.exposeFunction('offer', async (name, sdp) => {
    const answer = await hosts.get(name)(actor, sdp)
    return delayedAnswer(answer, delays[name][index])
  })
  return page.evaluate(names => Promise.all(names.map(async name => {
    const pc = new RTCPeerConnection({ iceServers: [] })
    try {
      pc.addTransceiver('audio', { direction: 'recvonly' })
      const offer = await pc.createOffer()
      await pc.setLocalDescription(offer)
      const answer = await window.offer(name, offer.sdp)
      await pc.setRemoteDescription({ type: 'answer', sdp: answer })
      const start = performance.now()
      while (performance.now() - start < 3500) {
        if (pc.connectionState === 'connected') {
          const stats = await pc.getStats()
          const transport = [...stats.values()].find(r => r.type === 'transport')
          const rtt = stats.get(transport?.selectedCandidatePairId)?.currentRoundTripTime
          if (Number.isFinite(rtt)) return { name, connected: true, rtt_ms: Math.round(rtt * 1000) }
        }
        await new Promise(resolve => setTimeout(resolve, 50))
      }
      return { name, connected: pc.connectionState === 'connected', rtt_ms: null }
    } finally {
      pc.close()
    }
  })), [...hosts.keys()])
}

async function main() {
  const hosts = new Map()
  for (const name of Object.keys(delays)) hosts.set(name, await fixture())
  const browser = await chromium.launch()
  cleanup.push(() => browser.close())
  const rows = await Promise.all(actors.map((actor, i) => measure(browser, actor, i, hosts)))
  const ranking = [...hosts.keys()].map(name => {
    const results = rows.map(row => row.find(x => x.name === name))
    const times = results.map(x => x.rtt_ms)
    const eligible = results.every(x => x.connected && x.rtt_ms !== null)
    return { name, times, eligible, worst: eligible ? Math.max(...times) : null,
      mean: eligible ? times.reduce((a, b) => a + b, 0) / times.length : null }
  })
  console.log(browser.version(), JSON.stringify(ranking))
  for (const [i, row] of rows.entries()) {
    for (const path of row) {
      assert.equal(path.connected, delays[path.name][i] !== null, actors[i] + ' -> ' + path.name)
      assert.equal(path.rtt_ms !== null, path.connected)
    }
  }
  const candidates = ranking.filter(x => x.eligible).sort((a, b) => a.worst - b.worst || a.mean - b.mean)
  assert.deepEqual(candidates.map(x => x.name), ['Y', 'X'])
}

try {
  await main()
} finally {
  for (const close of cleanup.reverse()) await close()
}
