import { execFileSync, spawn } from 'node:child_process'
import { createServer } from 'node:http'
import { createInterface } from 'node:readline'
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { homedir, tmpdir, userInfo } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const deno = process.env.BUCKYOS_SDK_TOOL_DENO ?? join(homedir(), '.deno/bin/deno')
const jobFile = process.env.AIWS_JOB_FILE ?? fileURLToPath(new URL('../../../../buckyos-websdk/cli/runtime/aiws_job.ts', import.meta.url))
const bin = fileURLToPath(new URL('./bin', import.meta.url))

export class Lab {
  constructor() {
    this.dir = mkdtempSync(join(tmpdir().startsWith('/dev/') ? '/tmp' : tmpdir(), 'aiws-lab-'))
    this.state = join(this.dir, '.aiws-rehearsal')
    mkdirSync(join(this.state, 'origin'), { recursive: true })
    writeFileSync(join(this.dir, '.gitconfig'), `[user]\nname = Lab\nemail = lab@example.com\n[url "${this.state}/origin/"]\ninsteadOf = https://github.com/\n[init]\ndefaultBranch = main\n`)
    this.github({ login: 'lab-bot', repos: {}, faults: [] })
    this.agent()
  }

  github(change) {
    const path = join(this.state, 'github.json')
    let state = typeof change === 'object' ? change : JSON.parse(readFileSync(path, 'utf8'))
    if (typeof change === 'function') change(state)
    if (change) writeFileSync(path, JSON.stringify(state))
    return state
  }

  agent(...steps) {
    writeFileSync(join(this.state, 'agent.json'), JSON.stringify(steps))
  }

  calls(name) {
    try {
      return readFileSync(join(this.state, name + '.log'), 'utf8').trim().split('\n').filter(Boolean).map((line) => JSON.parse(line))
    } catch {
      return []
    }
  }

  repo(path, base, files) {
    const work = join(this.dir, 'seed', path)
    const git = (cwd, ...args) => execFileSync('git', ['-c', 'user.name=Seed', '-c', 'user.email=seed@example.com', ...args], { cwd, stdio: 'pipe' })
    for (const [name, text] of Object.entries(files)) {
      mkdirSync(dirname(join(work, name)), { recursive: true })
      writeFileSync(join(work, name), text, name === '.aiws/prepare' ? { mode: 0o755 } : undefined)
    }
    git(work, 'init', '--quiet', '--initial-branch', base)
    git(work, 'add', '--all')
    git(work, 'commit', '--quiet', '--message', 'seed')
    const origin = join(this.state, 'origin', path + '.git')
    mkdirSync(dirname(origin), { recursive: true })
    git(this.dir, 'clone', '--quiet', '--bare', work, origin)
    this.github((state) => {
      state.repos[path] = { id: 'R_' + path.replace('/', '_'), default: base, permission: 'WRITE', issues_on: true, last: 10, issues: [], pulls: [], runs: {} }
    })
  }

  async start({ port, service, token, machines }) {
    this.machines = machines
    this.running = new Set()
    this.service = service
    this.server = createServer(async (request, response) => {
      const data = []
      for await (const chunk of request) data.push(chunk)
      const body = JSON.parse(Buffer.concat(data).toString())
      response.setHeader('content-type', 'application/json')
      if (body.method !== 'macro.start') return response.end(JSON.stringify({ sys: [body.sys[0]], error: 'unsupported' }))
      response.end(JSON.stringify({ sys: [body.sys[0]], result: { accepted: true, run_id: body.params.run_id } }))
      this.carry(token, body.params).catch(console.error)
    })
    await new Promise((resolve, reject) => {
      this.server.once('error', reject)
      this.server.listen(Number(port), '127.0.0.1', resolve)
    })
    return this
  }

  async rpc(token, method, params) {
    const r = await fetch(this.service, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ sys: [1, token], method, params }) })
    const body = await r.json()
    if (body.error || body.result?.ok === false) throw Error(method + ' ' + JSON.stringify(body.error ?? body.result.error))
    return body.result
  }

  async carry(token, { workspace_id, run_id, claim_token }) {
    const claimed = await this.rpc(token, 'proc.claim', { workspace_id, run_id, claim_token })
    if (!claimed.run_token) return
    const call = (method, args) => this.rpc(claimed.run_token, method, { workspace_id, run_id, attempt: claimed.attempt, ...args })
    const children = new Set()
    let cancelled = false
    const cancel = () => {
      cancelled = true
      for (const child of children) {
        try { process.kill(-child.pid, 'SIGKILL') } catch {}
      }
    }
    const launch = (cwd, args, env) => {
      if (cancelled) throw Error('cancelled')
      const child = spawn(deno, ['run', '--quiet', '--no-config', '--no-prompt', '--no-remote', ...args], {
        cwd, detached: true, env: { NO_COLOR: '1', DENO_DIR: join(this.dir, '.deno'), ...env },
      })
      children.add(child)
      child.stderr.pipe(process.stderr, { end: false })
      child.stdin.on('error', () => {})
      const status = new Promise((resolve, reject) => {
        child.once('error', reject)
        child.once('close', (code) => { children.delete(child); resolve(code) })
      })
      return { child, status }
    }
    // a kind of job that starts a program of its own adds it here, to be stopped with the run
    launch.children = children
    this.running.add(cancel)
    const timer = setInterval(() => {
      call('proc.heartbeat', {}).then((r) => r.cancel && cancel()).catch(cancel)
    }, 750)
    try {
      const root = mkdtempSync(join(this.dir, 'program-'))
      const { files } = await call('proc.files', {})
      const source = claimed.stage.source
      files['program/main.js'] = { text: source }
      for (const [name, file] of Object.entries(files)) {
        if (name.split(/[\\/]/).some((part) => !part || part === '..' || part === '.')) throw Error('invalid path')
        const path = join(root, name)
        mkdirSync(dirname(path), { recursive: true })
        writeFileSync(path, file.text ?? Buffer.from(file.base64, 'base64'))
      }
      mkdirSync(join(root, 'output'), { recursive: true })
      const { child, status } = launch(root, ['--allow-read=' + root, '--allow-write=' + join(root, 'output'), 'lib/run.js', '--bridge'])
      const counts = new Map()
      const artifacts = new Map()
      for await (const line of createInterface({ input: child.stdout })) {
        if (!line.startsWith('\x1eaiws ')) continue
        const msg = JSON.parse(line.slice(6))
        if (msg.op !== 'buckyos.command') throw Error('unsupported operation')
        const { id, version, resource, args } = msg.req
        const name = id + '/' + resource
        const nth = counts.get(name) ?? 0
        counts.set(name, nth + 1)
        const store = 'lab-' + resource
        const begun = await call('proc.step', { phase: 'begin', kind: 'command', store_id: store, nth, id, version, resource, args })
        let body = begun.result
        if (begun.state !== 'done') {
          const start = Date.now()
          const job = { ...begun.request, operation_id: begun.op_id }
          const reply = await this.runJob(launch, job, artifacts, store).catch((error) => {
            if (!cancelled) throw error
            return { ok: false, error: { code: 'RUN_CANCELLED', message: 'device job stopped' } }
          })
          body = reply.ok ? { result: reply.result } : { error: { code: reply.error.code, detail: reply.error.message } }
          const receipt = await call('proc.step', { phase: 'end', key: begun.key, state: 'done', result: { ...body, duration_ms: Date.now() - start } })
          if (cancelled) throw Error('cancelled')
          body = receipt.result
        }
        if (body.error) body = { code: body.error.code, error: body.error.detail }
        child.stdin.write(JSON.stringify({ id: msg.id, body }) + '\n')
      }
      // a macro that threw says so in its results: the service ends the run with it, as it does for the real runner
      await status
      const results = JSON.parse(readFileSync(join(root, 'output/.aiws/results.json'), 'utf8'))
      await call('proc.program', { source, results, log: '', files: {} })
      await call('proc.report', { finished: true })
    } catch (e) {
      if (!cancelled) console.error(e)
      await call('proc.report', cancelled ? { cancelled: true } : { error: { code: 'INVALID_OPERATION', sub_code: 'PROGRAM_FAILED', detail: String(e) } })
    } finally {
      clearInterval(timer)
      this.running.delete(cancel)
      cancel()
    }
  }

  async runJob(launch, job, artifacts) {
    const { binding, args } = job
    const repos = Object.keys(this.github().repos)
    const expected = this.binding(binding.runtime_id, repos)
    if (binding.profile_id !== expected.profile_id || binding.isolated !== expected.isolated) throw Error('unexpected device')
    const cwd = this.work(expected.runtime_id)
    const dst = join(cwd, 'artifacts')
    mkdirSync(dst, { recursive: true })
    for (const ref of [args.artifact, ...(args.repos ?? []).map((one) => one.artifact)].filter(Boolean)) {
      if (!artifacts.has(ref.id) || !/^[a-f0-9]{64}$/.test(ref.id) || ref.id !== ref.sha256) throw Error('unknown artifact')
      copyFileSync(artifacts.get(ref.id), join(dst, ref.id))
    }
    const { child, status } = launch(cwd, ['--allow-read', '--allow-write', '--allow-run', '--allow-env', '--allow-sys', jobFile], {
      HOME: this.dir, LANG: 'C.UTF-8', PATH: bin + ':' + (process.env.AIWS_LAB_PATH ?? process.env.PATH),
      AIWS_REPOS: repos.join(','), AIWS_WORKSPACES: job.workspace_id, AIWS_ISOLATED: expected.isolated ? '1' : '0',
    })
    child.stdin.end(JSON.stringify(job))
    const chunks = []
    for await (const chunk of child.stdout) chunks.push(chunk)
    if (await status !== 0) throw Error('device job stopped')
    const reply = JSON.parse(Buffer.concat(chunks).toString())
    for (const ref of [reply.result?.artifact, ...(reply.result?.repos ?? []).map((one) => one.artifact)].filter(Boolean)) {
      if (!/^[a-f0-9]{64}$/.test(ref.id) || ref.id !== ref.sha256) throw Error('invalid artifact')
      artifacts.set(ref.id, join(dst, ref.id))
    }
    return reply
  }

  binding(runtime_id, repos) {
    const machine = this.machines.find((one) => one.runtime_id === runtime_id)
    if (!machine) throw Error('unknown device ' + runtime_id)
    return {
      runtime_id,
      executor_id: 'exec-' + runtime_id,
      profile_id: 'vibe-' + runtime_id,
      name: machine.name,
      os: machine.os ?? 'linux',
      account: userInfo().username,
      repos,
      isolated: runtime_id !== 'rt_ood',
    }
  }

  work(id) {
    return join(this.dir, id, 'work')
  }

  close() {
    this.server?.closeAllConnections()
    this.server?.close()
    for (const cancel of this.running ?? []) cancel()
    rmSync(this.dir, { recursive: true, force: true })
  }
}
