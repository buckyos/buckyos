import { createServer, type IncomingMessage, type Server } from 'node:http'
import { setTimeout as delay } from 'node:timers/promises'
import type { Api } from './fixtures'

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any

const TOKEN = 'tok-coder'

async function bodyOf(request: IncomingMessage): Promise<Json> {
  const chunks: Buffer[] = []
  for await (const chunk of request) chunks.push(chunk as Buffer)
  return JSON.parse(Buffer.concat(chunks).toString('utf8'))
}

export class CommandAgent {
  readonly commands: string[] = []
  readonly starts: string[] = []
  /** What each run was given. */
  readonly params: Json[] = []
  readonly denials: string[] = []
  startError?: string
  fixture?: { id: string; resource?: string; args: Json; result: Json; denied?: { id: string; resource?: string; args: Json } }
  hold = false
  private held: (() => void)[] = []
  private readonly server: Server
  private readonly api: Api

  constructor(api: Api) {
    this.api = api
    this.server = createServer((request, response) => {
      void bodyOf(request).then((body) => {
        const answer = this.answer(body.method as string, body.params)
        response.setHeader('content-type', 'application/json')
        response.end(JSON.stringify({ ...answer, sys: [body.sys?.[0] ?? 0] }))
      })
    })
  }

  async listen(): Promise<this> {
    const port = Number(process.env.AIWS_E2E_AGENT_PORT)
    await new Promise<void>((resolve, reject) => { this.server.once('error', reject); this.server.listen(port, '127.0.0.1', resolve) })
    return this
  }

  async close() {
    this.release()
    this.server.closeAllConnections()
    await new Promise((resolve) => this.server.close(resolve))
  }

  release() {
    this.hold = false
    for (const go of this.held.splice(0)) go()
  }

  private answer(method: string, params: Json): Json {
    if (method === 'macro.start') {
      this.starts.push(params.run_id)
      if (this.startError) return { error: this.startError }
      void this.carry(params.workspace_id, params.run_id, params.claim_token)
      return { result: { accepted: true, run_id: params.run_id } }
    }
    return { error: `unknown method ${method}` }
  }

  private async carry(workspace_id: string, run_id: string, claim_token: string) {
    const claimed = await this.api.rpc(TOKEN, 'proc.claim', { workspace_id, run_id, claim_token })
    if (!claimed.run_token) return
    const call = (method: string, p: Json) => this.api.rpc(claimed.run_token as string, method, { workspace_id, run_id, attempt: claimed.attempt, ...p })
    try {
      const { files } = await call('proc.files', {})
      const params = JSON.parse(files['request.json'].text).params ?? {}
      this.params.push(params)
      const fixture = this.fixture
      const step = { phase: 'begin', kind: 'command', version: 1, nth: 0, resource: fixture ? fixture.resource ?? 'project' : 'zone', store_id: fixture ? 'test-store' : undefined }
      if (fixture?.denied) {
        const attempted = await call('proc.step', { ...step, ...fixture.denied })
        if (attempted.ok) throw new Error('The read-only job was allowed to write')
        this.denials.push(attempted.error.sub_code)
      }
      const begun = await call('proc.step', { ...step, id: fixture?.id ?? 'system.info', args: fixture?.args ?? {} })
      if (!begun.ok) throw new Error(JSON.stringify(begun.error))
      let receipt = begun
      if (begun.state !== 'done') {
        this.commands.push(begun.op_id)
        if (this.hold) {
          const released = new Promise<void>((resolve) => this.held.push(resolve))
          while (this.hold) {
            await Promise.race([released, delay(1000)])
            if (this.hold && (await call('proc.heartbeat', {})).cancel) break
          }
        }
        const result = fixture?.id === 'external.run'
          ? { ...fixture.result, store_id: step.store_id, op_id: begun.op_id }
          : fixture?.result ?? { version: '0.7.101' }
        receipt = await call('proc.step', { phase: 'end', key: begun.key, state: 'done', result: { result, duration_ms: 12 } })
      }
      if (!receipt.ok) throw new Error(JSON.stringify(receipt.error))
      const result = receipt.result.result
      const version = result.version ?? result.sha ?? result.html_url ?? result.state
      if ((await call('proc.heartbeat', {})).cancel) { await call('proc.report', { cancelled: true }); return }
      const results = {
        results: [
          { name: 'tasks', type: 'rows', input: 'tasks', rows: [{ 编号: params.todo, 状态: version ? '完成' : '失败' }], key: ['编号'], fields: ['编号', '状态'], title: '任务' },
          { name: 'report', type: 'text', markdown: version, title: '报告' },
        ],
        facts: {}, checks: [], external: [], ai: {}, declare: claimed.stage.manifest, error: null, error_code: null,
      }
      await call('proc.program', { source: claimed.stage.source, results, log: '', files: {} })
      await call('proc.report', { finished: true })
    } catch (e) {
      await call('proc.report', { error: { code: 'INVALID_OPERATION', sub_code: 'PROGRAM_FAILED', detail: String(e) } }).catch(() => undefined)
    }
  }
}
