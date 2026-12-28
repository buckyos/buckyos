import { buckyos } from 'buckyos'
import { createAICCMgr, type UsageBreakdownDimension, type UsageScope } from '../../src/api/aicc_mgr.ts'

/* Run with:
 *   deno test --no-check -A --config tests/datamodel/messagehub.deno.json tests/datamodel/aicc-usage-scope.test.ts */

function assert(condition: unknown, message: string): asserts condition {
  if (!condition) throw new Error(message)
}

type Sdk = { getAccountInfo: () => Promise<unknown>; getServiceRpcClient: (service: string) => unknown }

async function withUsageRpc(call: (method: string, params: Record<string, unknown>) => Promise<unknown>, run: () => Promise<void>) {
  const sdk = buckyos as unknown as Sdk
  const originalAccountInfo = sdk.getAccountInfo
  const originalClient = sdk.getServiceRpcClient
  sdk.getAccountInfo = async () => ({ session_token: 'test-session' })
  sdk.getServiceRpcClient = () => ({ call })
  try {
    await run()
  } finally {
    sdk.getAccountInfo = originalAccountInfo
    sdk.getServiceRpcClient = originalClient
  }
}

const GROUP_KEYS: Record<UsageBreakdownDimension, string> = {
  provider: 'provider_instance_name', model: 'provider_model', app: 'caller_app_id',
  apiType: 'capability', user: 'user_id', group: 'user_group',
}

Deno.test('each usage part is its own query in the same explicit scope, and only computes its part', async () => {
  const sent: Record<string, unknown>[] = []
  const executionStates = {
    'event-1': 'succeeded', 'event-2': 'failed', 'event-3': 'submitted',
    'event-4': 'queued', 'event-5': 'running', 'event-6': 'cancelled',
  }
  const aggregate = {
    total_requests: 3,
    total_tokens: 120,
    finance_totals: [{ currency: 'usd', amount: 0.25 }, { currency: 'EUR', amount: 0.5 }],
    finance_complete: false,
    credit_total: '1.25',
    credit_complete: false,
  }
  await withUsageRpc(async (method, params) => {
    assert(method === 'usage.query', 'usage reads must not require provider management RPCs')
    sent.push(params)
    const key = (params.group_by as string[] | undefined)?.[0]
    if (params.output_mode === 'groups') {
      // Capabilities of one API type are merged; the rest page by offset.
      const values = key === 'capability' ? ['llm.chat', 'llm.code', 'image.txt2img'] : [key === 'user_id' ? 'bob' : key === 'user_group' ? 'type:user' : key === 'caller_app_id' ? '' : 'model@provider']
      return { grouped: values.map((value) => ({ group: { [key!]: value }, aggregate })), next_group_offset: key === 'provider_model' ? 20 : undefined }
    }
    if (params.output_mode === 'page') {
      return {
        total_count: 7,
        events: [...Object.keys(executionStates), 'old-event'].map((id) => ({
          event_id: id, tenant_id: 'tenant-bob', user_id: 'bob', created_at_ms: 1_700_000_000_000,
          provider_model: 'model@provider', total_tokens: 120, credit: '0.5', credit_status: 'charged',
        })),
        execution_states: executionStates,
      }
    }
    assert(params.output_mode === 'summary' && !params.group_by, 'totals are summaries without groups')
    return { total: aggregate, buckets: params.time_bucket ? [{ bucket_start_ms: 1_700_000_000_000, aggregate }] : [] }
  }, async () => {
    const manager = createAICCMgr({ useMock: false })
    const initialSummary = manager.getUsageSummary()
    const scopes: UsageScope[] = [{}, { zoneWide: true }, { zoneWide: true, userId: 'bob' }]
    for (const scope of scopes) {
      sent.length = 0
      const totals = await manager.queryUsageTotals(scope)
      assert(totals.total_tokens === 120 && totals.total_requests === 3, 'aggregate totals are preserved')
      assert(totals.today_tokens === 120 && totals.this_month_tokens === 120, 'short windows are queried in the same scope')
      assert(totals.finance_totals.length === 2 && !totals.finance_complete, 'costs keep separate currencies and stay incomplete')
      assert(totals.credit_total === '1.25' && !totals.credit_complete, 'AI Credit totals and their completeness are kept')
      assert(totals.trend[0].tokens === 120, 'trend carries scoped aggregates')
      assert(sent.length === 3 && sent.filter((params) => params.time_bucket === 'day').length === 1, 'totals are three summaries, one with the daily trend')

      const users = await manager.queryUsageBreakdown(scope, 'user', { limit: 1000 })
      assert(users.rows[0].key === 'bob' && users.rows[0].credit_total === '1.25', 'user breakdown uses user_id and keeps AI Credit')
      assert(users.rows[0].finance_totals.length === 2, 'per-user costs preserve separate currencies')
      const models = await manager.queryUsageBreakdown(scope, 'model', { limit: 20, offset: 40 })
      assert(models.nextOffset === 20 && models.rows[0].key === 'model@provider', 'a breakdown page says where the next one starts')
      const modelQuery = sent.at(-1)!
      assert(modelQuery.group_limit === 20 && modelQuery.group_offset === 40, 'breakdowns page on the server')
      const apps = await manager.queryUsageBreakdown(scope, 'app', { limit: 20 })
      assert(apps.rows[0].key === 'system', 'calls without an App show as system')
      const apiTypes = await manager.queryUsageBreakdown(scope, 'apiType', { limit: 20 })
      assert(apiTypes.nextOffset === undefined && apiTypes.rows[0].key === 'llm' && apiTypes.rows[0].total_tokens === 240, 'capabilities merge into API types')
      assert(apiTypes.rows[0].credit_total === '2.5' && apiTypes.rows[1].key === 'image', 'merged API types add up their AI Credit')
      assert(sent.at(-1)!.group_limit === 1000, 'API types read every capability at once')
      for (const dimension of Object.keys(GROUP_KEYS) as UsageBreakdownDimension[]) {
        sent.length = 0
        await manager.queryUsageBreakdown(scope, dimension, { limit: 20 })
        assert(sent.length === 1 && sent[0].output_mode === 'groups' && (sent[0].group_by as string[])[0] === GROUP_KEYS[dimension], `${dimension} is one group page`)
      }

      sent.length = 0
      const filtered = await manager.queryUsageFilteredTotal({ scope, timeRange: { startTimeMs: 0, endTimeMs: Date.now() }, filters: { providerInstanceNames: ['provider'] } })
      assert(filtered.total_requests === 3 && sent.length === 1, 'the filtered total is one summary')
      const page = await manager.queryUsageEvents({
        scope, timeRange: { startTimeMs: 0, endTimeMs: Date.now() }, limit: 10,
        filters: { providerInstanceNames: ['provider'] },
      })
      assert(sent.at(-1)!.output_mode === 'page', 'the event list asks only for its page and count')
      assert(page.totalRequests === 7, 'the event count comes from total_count')
      assert(page.events[0].user_id === 'bob' && page.events[0].tenant_id === 'tenant-bob', 'event ownership and tenant remain distinct')
      assert(page.events[0].credit === '0.5' && page.events[0].credit_status === 'charged', 'events carry their AI Credit')
      assert(page.events.map((event) => event.status).join(',') === 'success,failed,pending,pending,pending,cancelled,unknown', 'event status reflects its execution, including a missing record')
      for (const params of sent) {
        assert(params.zone_wide === (scope.zoneWide === true), 'every request carries the selected system/personal boundary')
        const filters = params.filters as Record<string, unknown>
        assert(JSON.stringify(filters.user_ids) === JSON.stringify(scope.userId ? [scope.userId] : undefined), 'every part carries the selected user')
        assert((filters.provider_instance_names as string[])[0] === 'provider', 'scope composes with existing detail filters')
      }
      assert(manager.getUsageSummary() === initialSummary, 'viewing another user does not replace the cached personal summary')
    }
  })
})

Deno.test('a failed usage part rejects alone instead of showing an empty breakdown', async () => {
  await withUsageRpc(async (_method, params) => {
    if ((params.group_by as string[] | undefined)?.includes('user_id')) throw new Error('usage unavailable')
    return params.output_mode === 'groups' ? { grouped: [] } : { total: { total_requests: 1, total_tokens: 5 } }
  }, async () => {
    const manager = createAICCMgr({ useMock: false })
    let error: unknown
    try {
      await manager.queryUsageBreakdown({ zoneWide: true }, 'user', { limit: 1000 })
    } catch (caught) {
      error = caught
    }
    assert(error instanceof Error && error.message === 'usage unavailable', 'failed group query must remain visible to the dashboard')
    assert((await manager.queryUsageTotals({ zoneWide: true })).total_tokens === 5, 'the other parts still load')
  })
})

Deno.test('mock usage scopes separate personal, system and per-user totals, breakdowns and events', async () => {
  const originalLocation = Object.getOwnPropertyDescriptor(globalThis, 'location')
  Object.defineProperty(globalThis, 'location', { configurable: true, value: { search: '?aiccScenario=populated' } })
  try {
    const manager = createAICCMgr({ useMock: true })
    const users = (scope: UsageScope) => manager.queryUsageBreakdown(scope, 'user', { limit: 1000 })
    const all = await manager.queryUsageTotals({ zoneWide: true })
    const own = await manager.queryUsageTotals({})
    const bob = await manager.queryUsageTotals({ zoneWide: true, userId: 'bob' })
    const allUsers = (await users({ zoneWide: true })).rows
    assert(allUsers.length === 3, 'the fixture has multiple owners')
    const ownUsers = (await users({})).rows
    assert(ownUsers.length === 1 && ownUsers[0].key === 'alice', 'personal usage belongs to the current account')
    const bobUsers = (await users({ zoneWide: true, userId: 'bob' })).rows
    assert(bobUsers.length === 1 && bobUsers[0].key === 'bob', 'selecting bob excludes other owners')
    assert(all.total_tokens > own.total_tokens && all.total_tokens > bob.total_tokens, 'system totals exceed each selected user')
    assert(allUsers.reduce((total, user) => total + user.total_tokens, 0) === all.total_tokens, 'per-user breakdown reconciles to the system aggregate')
    assert(allUsers.every((user, index) => index === 0 || allUsers[index - 1].total_tokens >= user.total_tokens), 'largest users come first')
    const first = await manager.queryUsageBreakdown({ zoneWide: true }, 'model', { limit: 1 })
    const second = await manager.queryUsageBreakdown({ zoneWide: true }, 'model', { limit: 1, offset: first.nextOffset })
    assert(first.rows.length === 1 && first.nextOffset === 1 && second.rows[0].key !== first.rows[0].key, 'model breakdown pages in order')
    for (const [scope, owner] of [[{}, 'alice'], [{ zoneWide: true, userId: 'bob' }, 'bob']] as const) {
      const page = await manager.queryUsageEvents({ scope, timeRange: { startTimeMs: 0, endTimeMs: Date.now() }, limit: 200 })
      assert(page.events.length > 0 && page.events.every((event) => event.user_id === owner), 'event owner matches the selected scope')
      const total = await manager.queryUsageFilteredTotal({ scope, timeRange: { startTimeMs: 0, endTimeMs: Date.now() } })
      assert(total.total_requests === page.totalRequests, 'the filtered total counts the same events as the list')
    }
  } finally {
    if (originalLocation) Object.defineProperty(globalThis, 'location', originalLocation)
    else Reflect.deleteProperty(globalThis, 'location')
  }
})
