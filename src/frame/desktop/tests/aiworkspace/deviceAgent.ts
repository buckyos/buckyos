import { createServer, type IncomingMessage, type Server } from 'node:http'
import type { Api } from './fixtures'

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any

export interface Machine { runtime_id: string; name: string; os: string; arch?: string; online?: boolean; missing?: string[]; hosts_buckyos?: boolean; roots?: string[] }

const TOKEN = 'tok-coder'

async function bodyOf(request: IncomingMessage): Promise<Json> {
  const chunks: Buffer[] = []
  for await (const chunk of request) chunks.push(chunk as Buffer)
  return JSON.parse(Buffer.concat(chunks).toString('utf8'))
}

export class DeviceAgent {
  readonly commands: { device: string; cmd: string }[] = []
  readonly starts: string[] = []
  hold = false
  silent = false
  exit = 0
  private held: (() => void)[] = []
  private readonly server: Server
  private readonly api: Api
  readonly machines: Machine[]

  constructor(api: Api, machines: Machine[]) {
    this.api = api
    this.machines = machines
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

  machine(id: string): Machine {
    const found = this.machines.find((m) => m.runtime_id === id)
    if (!found) throw new Error(`no machine ${id}`)
    return found
  }

  release() {
    this.hold = false
    for (const go of this.held.splice(0)) go()
  }

  private target(m: Machine, wanted: Json): Json {
    const online = m.online !== false
    const commands = (wanted.commands ?? []) as string[]
    return {
      alias: wanted.alias, runtime_id: m.runtime_id, name: m.name, os: m.os, arch: m.arch ?? 'x86_64', online, exec: online, checked_at: new Date().toISOString(), profile_id: 'nxp_1', executor_id: 'nxe_1',
      tools: Object.fromEntries(commands.map((c) => [c, m.missing?.includes(c) ? { present: false } : { present: true, version: '1.2.3' }])),
      root: wanted.root ?? m.roots?.[0] ?? '/srv/work', roots: m.roots ?? ['/srv/work'], account: 'dev', hosts_buckyos: Boolean(m.hosts_buckyos),
    }
  }

  private answer(method: string, params: Json): Json {
    if (method === 'macro.targets') {
      const wanted = params.targets as Json[] | undefined
      if (!wanted) return { result: { targets: this.machines.map((m) => this.target(m, { commands: params.commands })) } }
      return { result: { targets: wanted.map((w) => {
        const m = this.machines.find((x) => x.runtime_id === w.runtime_id)
        return m ? this.target(m, w) : { alias: w.alias, runtime_id: w.runtime_id, online: false, exec: false, error: { code: 'TARGET_NOT_FOUND', detail: 'no such device' } }
      }) } }
    }
    if (method === 'macro.start') {
      this.starts.push(params.run_id)
      if (!this.silent) void this.carry(params.workspace_id, params.run_id, params.claim_token)
      return { result: { accepted: true, run_id: params.run_id } }
    }
    return { error: `unknown method ${method}` }
  }

  private async carry(workspace_id: string, run_id: string, claim_token: string) {
    const claimed = await this.api.rpc(TOKEN, 'proc.claim', { workspace_id, run_id, claim_token })
    if (!claimed.run_token) return
    const call = (method: string, p: Json) => this.api.rpc(claimed.run_token as string, method, { workspace_id, run_id, attempt: claimed.attempt, ...p })
    const dev = claimed.stage.targets.dev
    const step = async (kind: string, name: Json, result: (request: Json) => Json) => {
      const begun = await call('proc.step', { phase: 'begin', kind, target: 'dev', params: null, file: null, nth: 0, device: { runtime_id: dev.runtime_id, profile_id: 'nxp_1', executor_id: 'nxe_1', store_id: 'st_1' }, ...name })
      if (begun.state === 'done') return begun.result
      const given = result(begun.request)
      if (this.hold) await new Promise<void>((resolve) => { this.held.push(resolve) })
      return (await call('proc.step', { phase: 'end', key: begun.key, state: 'done', result: given })).result
    }
    try {
      const { files } = await call('proc.files', {})
      const params = JSON.parse(files['request.json'].text).params ?? {}
      const git = await step('exec', { action: 'status' }, (request) => {
        this.commands.push({ device: dev.runtime_id, cmd: request.cmd })
        return { exit_code: this.exit, stdout: '## main...origin/main\n', stderr: '', truncated: false, duration_ms: 12 }
      })
      if ((await call('proc.heartbeat', {})).cancel) { await call('proc.report', { cancelled: true }); return }
      const results = {
        results: [
          { name: 'tasks', type: 'rows', input: 'tasks', rows: [{ 编号: params.todo, 状态: git.exit_code === 0 ? '完成' : '失败' }], key: ['编号'], fields: ['编号', '状态'], title: '任务' },
          { name: 'report', type: 'text', markdown: `设备 ${dev.name}\n\n分支 ${String(git.stdout).trim()}\n\n退出码 ${git.exit_code}`, title: '报告' },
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
