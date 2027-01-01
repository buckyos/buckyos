/* A stand-in for the owner's Agent and its machines, on this computer: it takes a macro of the service as the Agent does,
 * runs its program, and starts the commands it names. A machine is a folder, with programs of its own in `bin` and the
 * Agent's work root in `work`. */
import { execFileSync, spawn } from 'node:child_process'
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { homedir, tmpdir } from 'node:os'
import { delimiter, dirname, join } from 'node:path'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'

const deno = process.env.BUCKYOS_SDK_TOOL_DENO ?? join(homedir(), '.deno/bin/deno')
const at = (path) => fileURLToPath(new URL(path, import.meta.url))
const TOOL = at('../../src/tools/buckyos-agent/aiws-packages/vibe-coding/console/device/workspace.py')

export class Lab {
  /** Every program a machine was asked for: the machine, the words of its command line and the operation. */
  started = []

  /** `machines`: `{ runtime_id, name, os, default? }`, as the Agent lists them. */
  constructor(machines) {
    this.dir = realpathSync(mkdtempSync(join(tmpdir(), 'aiws-lab-')))
    this.machines = machines.map((one, i) => ({ default: i === 0, ...one }))
    this.running = new Set()
    this.hub = { repos: {}, failing: '' }
    for (const { runtime_id, name, os } of machines) {
      const bin = join(this.dir, runtime_id, 'bin')
      mkdirSync(bin, { recursive: true })
      mkdirSync(this.work(runtime_id))
      copyFileSync(at('./bin/gh'), join(bin, 'gh'))
      const tool = join(bin, 'aiws-workspace')
      // the tool as it is installed, answering as the machine it is on here
      const system = { linux: '', windows: "platform.system, platform.release = lambda: 'Windows', lambda: '11'", macos: "platform.system, platform.release = lambda: 'Darwin', lambda: '27'" }[os]
      writeFileSync(tool, `#!/usr/bin/env python3\nimport platform, runpy\nplatform.node = lambda: ${JSON.stringify(name)}\n${system}\nrunpy.run_path(${JSON.stringify(TOOL)}, run_name='__main__')\n`)
      chmodSync(tool, 0o755)
    }
    this.github(() => {})
  }

  home(runtime_id) {
    return join(this.dir, runtime_id)
  }

  work(runtime_id) {
    return join(this.dir, runtime_id, 'work')
  }

  origin(name) {
    return join(this.dir, 'origin', name + '.git')
  }

  /** What `gh` answers on every machine: `{ repos: { 'owner/name': { issues, pulls } }, failing }`, in the fields of GraphQL. */
  github(change) {
    change(this.hub)
    for (const { runtime_id } of this.machines) writeFileSync(join(this.home(runtime_id), 'github.json'), JSON.stringify(this.hub))
  }

  /** A repository with one commit, on GitHub and as the origin a machine clones. */
  repo(name, base, files) {
    const work = join(this.dir, 'seed', name)
    const git = (cwd, ...args) => execFileSync('git', ['-c', 'user.name=Seed', '-c', 'user.email=seed@example.com', ...args], { cwd, stdio: 'pipe' })
    for (const [path, text] of Object.entries(files)) {
      mkdirSync(dirname(join(work, path)), { recursive: true })
      writeFileSync(join(work, path), text)
    }
    git(work, 'init', '--quiet', '--initial-branch', base)
    git(work, 'add', '--all')
    git(work, 'commit', '--quiet', '--message', 'seed')
    mkdirSync(dirname(this.origin(name)), { recursive: true })
    git(this.dir, 'clone', '--quiet', '--bare', work, this.origin(name))
    this.github((hub) => { hub.repos[name] = { issues: [], pulls: [] } })
  }

  async start({ port, service, token }) {
    this.service = service
    this.server = createServer(async (request, response) => {
      const data = []
      for await (const chunk of request) data.push(chunk)
      const { method, params, sys } = JSON.parse(Buffer.concat(data).toString())
      const answer = {
        'macro.start': () => ({ result: { accepted: true, run_id: params.run_id } }),
        'macro.runtimes': () => ({ result: { runtimes: this.machines } }),
      }[method]?.() ?? { error: 'unknown method ' + method }
      response.setHeader('content-type', 'application/json')
      response.end(JSON.stringify({ sys: [sys[0]], ...answer }))
      if (method === 'macro.start') this.carry(token, params).catch(console.error)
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
        try { process.kill(-child.pid, 'SIGKILL') } catch { /* it has ended */ }
      }
    }
    const launch = (program, args, options) => {
      const child = spawn(program, args, { detached: true, ...options })
      children.add(child)
      const status = new Promise((resolve, reject) => {
        child.once('error', reject)
        child.once('close', (code, signal) => resolve({ code, signal }))
      }).finally(() => children.delete(child))
      return { child, status }
    }
    this.running.add(cancel)
    const timer = setInterval(() => call('proc.heartbeat', {}).then((r) => r.cancel && cancel()).catch(cancel), 750)
    try {
      const root = mkdtempSync(join(this.dir, 'program-'))
      const source = claimed.stage.source
      const files = { ...(await call('proc.files', {})).files, 'program/main.js': { text: source } }
      for (const [name, file] of Object.entries(files)) {
        mkdirSync(dirname(join(root, name)), { recursive: true })
        writeFileSync(join(root, name), file.text ?? Buffer.from(file.base64, 'base64'))
      }
      mkdirSync(join(root, 'output'), { recursive: true })
      const { child, status } = launch(deno, ['run', '--quiet', '--no-config', '--no-prompt', '--no-remote', '--allow-read=' + root, '--allow-write=' + join(root, 'output'), 'lib/run.js', '--bridge'],
        { cwd: root, stdio: ['pipe', 'pipe', 'inherit'], env: { NO_COLOR: '1', DENO_DIR: join(this.dir, '.deno') } })
      child.stdin.on('error', () => {})
      const asked = new Map()
      for await (const line of createInterface({ input: child.stdout })) {
        if (!line.startsWith('\x1eaiws ')) continue
        const { id, op, req } = JSON.parse(line.slice(6))
        if (op !== 'exec') throw Error('unexpected ' + op)
        const { name, argv, runtime, cwd, env, timeout_ms } = req
        const runtime_id = runtime ?? claimed.stage.runtime?.runtime_id
        const request = JSON.parse(JSON.stringify({ argv, cwd, env, timeout_ms }))
        const same = JSON.stringify([runtime_id, name, request])
        asked.set(same, (asked.get(same) ?? -1) + 1)
        const machine = this.machines.find((one) => one.runtime_id === runtime_id)
        const begun = await call('proc.step', { phase: 'begin', name, runtime_id, request, nth: asked.get(same), device: { name: machine.name, store_id: 'lab-' + runtime_id, os: machine.os, account: 'dev' } })
        let { result } = begun
        if (begun.state !== 'done') {
          const from = Date.now()
          result = { result: await this.exec(launch, { runtime_id, words: begun.request.command, cwd, env, op_id: begun.op_id }), duration_ms: Date.now() - from }
          if (cancelled) result = { error: { code: 'RUN_CANCELLED', detail: 'the program was stopped' } }
          ;({ result } = await call('proc.step', { phase: 'end', key: begun.key, state: 'done', result }))
          if (cancelled) throw Error('cancelled')
        }
        const body = result.error ? { error: result.error.detail, code: result.error.code } : result
        child.stdin.write(JSON.stringify({ id, body }) + '\n')
      }
      await status
      // a macro that threw says so in its results: the service ends the run with it, as it does for the Agent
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

  /** The command line on its machine, as a program of that machine. */
  async exec(launch, { runtime_id, words, cwd = '', env, op_id }) {
    this.started.push({ runtime_id, words, op_id })
    const ended = (more) => ({ exit_code: null, signal: null, stdout: '', stderr: '', stdout_truncated: false, stderr_truncated: false, duration_ms: 1, ...more })
    const out = { stdout: '', stderr: '' }
    try {
      const { child, status } = launch(words[0], words.slice(1), {
        cwd: join(this.work(runtime_id), cwd), stdio: ['ignore', 'pipe', 'pipe'], env: { LANG: 'C.UTF-8', HOME: this.home(runtime_id), PATH: join(this.home(runtime_id), 'bin') + delimiter + process.env.PATH, ...env },
      })
      for (const stream of ['stdout', 'stderr']) child[stream].on('data', (chunk) => { out[stream] += chunk })
      const { code, signal } = await status
      return ended({ state: 'exited', exit_code: code, signal, ...out })
    } catch (error) {
      return ended({ state: 'start_failed', error: { code: 'COMMAND_FAILED', detail: words[0] + ' did not start: ' + error.message } })
    }
  }

  close() {
    this.server?.closeAllConnections()
    this.server?.close()
    for (const cancel of this.running) cancel()
    rmSync(this.dir, { recursive: true, force: true })
  }
}
