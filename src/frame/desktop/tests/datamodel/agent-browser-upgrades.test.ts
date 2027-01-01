import { decideUpgrade, earlierRequests, newerRequest, SPIDER_KEY, upgradeStage, type Spider, type Upgrade } from '../../src/app/agent-browser/site/data.ts'
import { upgradeWorkOf, upgradeWorks } from '../../src/app/agent-browser/site/upgradeWork.ts'

const SAMPLE = JSON.parse(Deno.readTextFileSync(new URL('../../../../../test/opendan/fixtures/site/spider.json', import.meta.url)))
const HN = 'news-ycombinator-com'
const YAHOO = 'news-yahoo-co-jp'

function equal(got: unknown, wanted: unknown) {
  if (JSON.stringify(got) !== JSON.stringify(wanted)) throw new Error(`got ${JSON.stringify(got)}, wanted ${JSON.stringify(wanted)}`)
}

const request = (id: string, state: string, source?: string) => ({ id, ...(source ? { source } : {}), title: id, summary: '', file: `upgrades/${id}.md`, goal_id: 'g', opened_at: 1, state })

const spiderOf = (upgrades: unknown[]): Spider => ({ owner_did: SAMPLE.owner_did, sources: [], upgrades: upgrades as Upgrade[], reading: true, maintainer: null, gardens: {} })

function libraryOf(file: Record<string, unknown>) {
  let etag = 1
  const store = {
    fetchObject: () => Promise.resolve(new Response(JSON.stringify(file), { headers: { ETag: String(etag) } })),
    putBytes: (_bucket: string, _key: string, body: string) => {
      for (const key of Object.keys(file)) delete file[key]
      Object.assign(file, JSON.parse(body))
      etag++
      return Promise.resolve()
    },
  }
  return { store, bucketId: 'b', userId: 'alice' } as unknown as Parameters<typeof decideUpgrade>[0]
}

const states = (file: Record<string, unknown>) => (file.upgrades as Array<{ id: string; state: string; decided_at?: number }>).map((item) => `${item.id}:${item.state}:${item.decided_at ?? ''}`)

Deno.test('what a request is at follows from the requests and from the result of its work', () => {
  const spider = spiderOf([
    request('a', 'accepted', HN), request('b', 'open', HN), request('c', 'accepted', YAHOO), request('d', 'closed', YAHOO),
    request('e', 'dismissed'), request('f', 'accepted'), request('g', 'open'),
  ])
  const [a, b, c, d, e, f, g] = spider.upgrades
  equal([a, b, c, d, e, f, g].map((item) => upgradeStage(spider, item, false)), ['waiting_decision', 'open', 'processing', 'done', 'dismissed', 'processing', 'open'])
  equal(upgradeStage(spider, c, true), 'waiting_upstream')
  equal(upgradeStage(spider, a, true), 'waiting_decision')
  equal(upgradeStage(spider, d, true), 'done')
  equal([newerRequest(spider, a)?.id, newerRequest(spider, c), newerRequest(spider, f), newerRequest(spider, b)], ['b', null, null, null])
  equal([earlierRequests(spider, b).map((item) => item.id), earlierRequests(spider, g), earlierRequests(spider, a)], [['a'], [], []])
})

Deno.test('"Not now" to a newer request also records it for the accepted requests of the same source; "Upgrade" records one', async () => {
  const file = { ...SAMPLE, upgrades: [request('a', 'accepted', HN), request('other', 'accepted', YAHOO), request('b', 'open', HN), request('late', 'open', HN)] }
  equal(await decideUpgrade(libraryOf(file), 'late', 'accepted', 5), true)
  equal(states(file), ['a:accepted:', 'other:accepted:', 'b:open:', 'late:accepted:5'])
  equal(await decideUpgrade(libraryOf(file), 'b', 'dismissed', 7), true)
  equal(states(file), ['a:dismissed:7', 'other:accepted:', 'b:dismissed:7', 'late:accepted:5'])
  equal(await decideUpgrade(libraryOf(file), 'b', 'accepted', 9), false)
  equal(await decideUpgrade(libraryOf(file), 'a', 'accepted', 9), false)
  equal(states(file), ['a:dismissed:7', 'other:accepted:', 'b:dismissed:7', 'late:accepted:5'])
  equal(SPIDER_KEY, '_data/spider.json')
})

Deno.test('the work of a request is found by the name in its result', () => {
  const read = (result: unknown) => ({ entry: { session_id: 's' }, state: { result: { answer: 'done', result } } })
  equal(upgradeWorkOf(read({ upgrade: 'a', goal_id: 'g' })), { upgrade: 'a', upstream: '' })
  equal(upgradeWorkOf(read({ upgrade: 'a', upstream: ' The shared fetcher drops cookies.\nSteps: … ' })), { upgrade: 'a', upstream: 'The shared fetcher drops cookies.\nSteps: …' })
  equal([upgradeWorkOf(read({ goal_id: 'g' })), upgradeWorkOf(read(null)), upgradeWorkOf({ entry: {} }), upgradeWorkOf(null)], [null, null, null, null])
  const works = upgradeWorks([
    { sid: 's1', title: 'T1', finishedAt: 10, work: { upgrade: 'a', upstream: 'old' } },
    { sid: 's3', title: 'T3', finishedAt: 30, work: { upgrade: 'b', upstream: '' } },
    { sid: 's2', title: 'T2', finishedAt: 20, work: { upgrade: 'a', upstream: '' } },
    { sid: 's4', title: 'T4', finishedAt: 40, work: null },
  ])
  equal(works, { a: { sid: 's2', title: 'T2', upstream: '' }, b: { sid: 's3', title: 'T3', upstream: '' } })
})
