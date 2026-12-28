import { spawnSync } from 'node:child_process'
import { createHash, randomBytes } from 'node:crypto'
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { request } from 'node:https'
import { join, resolve } from 'node:path'

const REFUSED = ['buckyos', 'buckyos-enterprise', 'fogworks', 'xunleiopen']
const NAME = /^[A-Za-z0-9][A-Za-z0-9-]{0,38}\/[A-Za-z0-9._-]{1,100}$/
const PREFIX = /^aiws-[0-9]{8}-[0-9a-f]{6}$/

export function options(argv = process.argv.slice(2)) {
  const out = { write: false, rest: [] }
  for (let i = 0; i < argv.length; i++) {
    const [name, value] = argv[i].split('=')
    if (name === '--write') out.write = true
    else if (name === '--config' || name === '--run') out[name.slice(2)] = value ?? argv[++i]
    else out.rest.push(argv[i])
  }
  return out
}

export function load(path = process.env.AIWS_VIBE_CONFIG) {
  if (!path) throw Error('Give the configuration: --config FILE or AIWS_VIBE_CONFIG. Start from config.example.json.')
  const config = JSON.parse(readFileSync(resolve(path), 'utf8'))
  const { github } = config
  const mine = Object.values(github.repos).map((repo) => github.org + '/' + repo.name)
  if (mine.length !== 2 || new Set(mine.map((one) => one.toLowerCase())).size !== 2) throw Error('github.repos names two repositories')
  for (const repo of [...mine, ...github.allow]) if (!NAME.test(repo)) throw Error('Not a repository: ' + repo)
  if (REFUSED.includes(github.org.toLowerCase())) throw Error(github.org + ' is not a test organization: nothing here may write to it')
  if (JSON.stringify([...mine].sort()) !== JSON.stringify([...github.allow].sort())) throw Error('github.allow must name exactly the two test repositories: ' + mine.join(', '))
  for (const device of Object.values(config.devices)) {
    if (device.runtime?.startsWith('exec-') && device.binding) device.binding.executor_id = device.runtime.slice(5)
  }
  config.path = resolve(path)
  return config
}

export const repoPath = (config, alias) => config.github.org + '/' + config.github.repos[alias].name

export function newRun() {
  return 'aiws-' + new Date().toISOString().slice(0, 10).replaceAll('-', '') + '-' + randomBytes(3).toString('hex')
}

export function runId(run) {
  if (!PREFIX.test(run ?? '')) throw Error('--run must be the id of a run, like aiws-20261227-0a1b2c')
  return run
}

export function archive(config, run) {
  const dir = join(config.archive, runId(run))
  mkdirSync(dir, { recursive: true, mode: 0o700 })
  return {
    dir,
    has: (name) => existsSync(join(dir, name)),
    read: (name) => JSON.parse(readFileSync(join(dir, name), 'utf8')),
    write: (name, value) => writeFileSync(join(dir, name), redact(typeof value === 'string' ? value : JSON.stringify(value, null, 2)) + '\n', { mode: 0o600 }),
  }
}

export function redact(text) {
  return String(text)
    .replace(/\b(gh[pousr]_|github_pat_|glpat-|sk-|xox[bp]-)[A-Za-z0-9_-]{10,}/g, '[redacted]')
    .replace(/\beyJ[A-Za-z0-9_-]{20,}\.[A-Za-z0-9_.-]+/g, '[redacted]')
    .replace(/(https?:\/\/)[^/\s:@]+:[^/\s@]+@/g, '$1[redacted]@')
    .replace(/(authorization:\s*)\S.*/gi, '$1[redacted]')
}

export function command(argv, more = {}) {
  const r = spawnSync(argv[0], argv.slice(1), { encoding: 'utf8', timeout: 120_000, maxBuffer: 64 * 1024 * 1024, ...more })
  return { ok: r.status === 0, code: r.status, out: r.stdout ?? '', err: redact(r.stderr || (r.error ? String(r.error.message) : '')) }
}

export class GitHub {
  constructor(config) {
    this.config = config
    const { GH_TOKEN, GITHUB_TOKEN, GH_ENTERPRISE_TOKEN, ...env } = process.env
    if (!config.github.reviewer_config_dir) throw Error('github.reviewer_config_dir names the login of the test account: your own gh login is never used')
    this.env = { ...env, GH_CONFIG_DIR: config.github.reviewer_config_dir, GH_PROMPT_DISABLED: '1', GIT_TERMINAL_PROMPT: '0', NO_COLOR: '1' }
  }

  run(args, more = {}) {
    return command(['gh', ...args], { env: this.env, ...more })
  }

  read(args) {
    const r = this.run(args)
    if (!r.ok) throw Error('gh ' + args.slice(0, 3).join(' ') + ': ' + r.err.trim())
    return r.out.trim()
  }

  json(args) {
    return JSON.parse(this.read(args) || 'null')
  }

  write(repo, args, body) {
    if (!this.config.github.allow.includes(repo)) throw Error(repo + ' is not in github.allow: nothing was written')
    const r = this.run([...args, '-R', repo, ...(body === undefined ? [] : ['--body-file', '-'])], { input: body ?? '' })
    if (!r.ok) throw Error('gh ' + args.slice(0, 2).join(' ') + ' on ' + repo + ': ' + r.err.trim())
    return r.out.trim()
  }

  refused(repo) {
    if (!this.config.github.allow.includes(repo)) throw Error(repo + ' is not in github.allow')
    const invalid = { issues: {}, pulls: {}, 'git/refs': { ref: 'refs/heads/none', sha: '0'.repeat(40) }, 'actions/workflows/none.yml/dispatches': {} }
    return Object.entries(invalid).filter(([path, body]) => {
      const r = this.run(['api', '--method', 'POST', 'repos/' + repo + '/' + path, '--input', '-'], { input: JSON.stringify(body) })
      return !/HTTP (422|404)/.test(r.err)
    }).map(([path]) => path)
  }

  git(cwd, args) {
    const r = command(['git', '-c', 'credential.helper=', '-c', 'credential.helper=!gh auth git-credential', ...args], { cwd, env: this.env, timeout: 600_000 })
    if (!r.ok) throw Error('git ' + args[0] + ': ' + r.err.trim())
    return r.out.trim()
  }

  clone(repo, dir) {
    if (!this.config.github.allow.includes(repo)) throw Error(repo + ' is not in github.allow')
    this.git(process.cwd(), ['clone', '--quiet', 'https://github.com/' + repo + '.git', dir])
  }

  push(repo, dir, branch) {
    if (!this.config.github.allow.includes(repo)) throw Error(repo + ' is not in github.allow: nothing was pushed')
    this.git(dir, ['push', '--quiet', 'https://github.com/' + repo + '.git', 'refs/heads/' + branch + ':refs/heads/' + branch])
  }

  all(path) {
    const rows = []
    for (let page = 1; ; page++) {
      const more = this.json(['api', path + '&per_page=100&page=' + page])
      rows.push(...more)
      if (more.length < 100) return rows
    }
  }

  issues(repo) {
    return this.all('repos/' + repo + '/issues?state=all').filter((one) => !one.pull_request)
      .map((one) => ({ number: one.number, title: one.title, state: one.state, url: one.html_url, author: one.user.login, body: one.body ?? '' }))
  }

  pulls(repo) {
    return this.all('repos/' + repo + '/pulls?state=all')
      .map((one) => ({ number: one.number, title: one.title, state: one.merged_at ? 'merged' : one.state, draft: one.draft, url: one.html_url, author: one.user.login, head: one.head.ref, base: one.base.ref, sha: one.head.sha, body: one.body ?? '' }))
  }
}

export class Zone {
  constructor(config, who = 'owner') {
    this.host = 'sys.' + config.zone.host
    this.at = config.zone.address
    this.ca = config.zone.ca_file ? readFileSync(config.zone.ca_file) : undefined
    this.who = config.zone[who]
    this.seq = 0
  }

  post(path, body, token) {
    return new Promise((done, failed) => {
      const { at } = this
      const lookup = at ? (name, options, answer) => (options.all ? answer(null, [{ address: at, family: 4 }]) : answer(null, at, 4)) : undefined
      const headers = { 'content-type': 'application/json', ...(token ? { authorization: 'Bearer ' + token } : {}) }
      const call = request({ host: this.host, path, method: 'POST', headers, ca: this.ca, lookup, timeout: 60_000 }, async (response) => {
        const parts = []
        for await (const part of response) parts.push(part)
        done({ status: response.statusCode, text: Buffer.concat(parts).toString('utf8') })
      })
      call.on('timeout', () => call.destroy(Error('no answer from ' + this.host + ' within a minute')))
      call.on('error', failed)
      call.end(JSON.stringify(body))
    })
  }

  async call(service, method, params, token = this.token) {
    const { status, text } = await this.post('/kapi/' + service, { method, params, sys: token ? [++this.seq, token] : [++this.seq] })
    if (status !== 200) throw Error(service + '.' + method + ': HTTP ' + status)
    const body = JSON.parse(text)
    if (body.error) throw Error(service + '.' + method + ': ' + redact(typeof body.error === 'string' ? body.error : JSON.stringify(body.error)))
    return body.result
  }

  async login() {
    const { user, password_file } = this.who
    const password = readFileSync(password_file, 'utf8').trimEnd()
    const nonce = Date.now()
    const digest = (text) => createHash('sha256').update(text).digest('base64')
    const pair = await this.call('verify-hub', 'login_by_password', {
      type: 'password', username: user, password: digest(digest(password + user + '.buckyos') + nonce), target: { kind: 'system', service_id: 'control-panel' }, login_nonce: nonce,
    }, null)
    this.token = pair.session_token
    return this
  }

  async nfs() {
    return (await this.post('/nfs/v1/hello', { args: {} }, this.token)).status
  }
}
