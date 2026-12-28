import { execFileSync, spawn } from 'node:child_process'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const bin = fileURLToPath(new URL('./bin', import.meta.url))

export class Lab {
  constructor() {
    this.dir = mkdtempSync(join(tmpdir(), 'aiws-lab-'))
    this.state = join(this.dir, 'github')
    mkdirSync(join(this.state, 'origin'), { recursive: true })
    writeFileSync(join(this.dir, 'gitconfig'), `[user]\nname = Lab\nemail = lab@example.com\n[url "${this.state}/origin/"]\ninsteadOf = https://github.com/\n[init]\ndefaultBranch = main\n`)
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
      writeFileSync(join(work, name), text)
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

  async start({ binary, port, service, token, machines }) {
    const env = { PATH: bin + ':' + (process.env.AIWS_LAB_PATH ?? '/usr/local/bin:/usr/bin:/bin'), LANG: 'C.UTF-8', AIWS_REHEARSAL: this.state, GIT_CONFIG_GLOBAL: join(this.dir, 'gitconfig'), GIT_CONFIG_NOSYSTEM: '1' }
    const config = join(this.dir, 'lab.json')
    writeFileSync(config, JSON.stringify({ listen: '127.0.0.1:' + port, service, token, dir: this.dir, machines: machines.map((machine) => ({ ...machine, env: { ...env, HOME: this.dir } })) }))
    this.child = spawn(binary, ['lab', config], { stdio: ['ignore', 'pipe', 'inherit'] })
    await new Promise((resolve, reject) => {
      this.child.once('exit', (code) => reject(Error('the devices stopped · ' + code)))
      this.child.stdout.on('data', (chunk) => String(chunk).includes('lab ready') && resolve())
    })
    return this
  }

  work(id) {
    return join(this.dir, id, 'work')
  }

  close() {
    this.child?.removeAllListeners('exit')
    this.child?.kill('SIGKILL')
    rmSync(this.dir, { recursive: true, force: true })
  }
}
