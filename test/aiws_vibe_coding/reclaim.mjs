import { checkArchive, validatePlan } from './plan.mjs'
import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { archive, command, GitHub, load, options, repoPath, runId } from './env.mjs'

const { config: path, run: given, write, rest } = options()
if (rest.length) throw Error('reclaim.mjs --config FILE --run RUN [--write]')
const config = load(path)
const run = runId(given)
validatePlan(config)
const gh = new GitHub(config)
const box = archive(config, run)
checkArchive(config, box)
const links = []
const plan = []

for (const alias of ['app', 'sdk']) {
  const repo = repoPath(config, alias)
  const mine = (one) => one.title.includes(run) || one.head?.startsWith(run + '/')
  for (const one of gh.pulls(repo).filter(mine)) {
    links.push(one.url)
    if (one.state === 'open') plan.push(['close ' + one.url, () => gh.write(repo, ['pr', 'close', String(one.number)])])
  }
  for (const one of gh.issues(repo).filter(mine)) {
    links.push(one.url)
    if (one.state === 'open') plan.push(['close ' + one.url, () => gh.write(repo, ['issue', 'close', String(one.number), '--reason', 'not planned'])])
  }
  const refs = gh.json(['api', 'repos/' + repo + '/git/matching-refs/heads/' + run + '/'])
  for (const { ref } of refs) {
    const branch = ref.replace('refs/heads/', '')
    plan.push(['delete the branch ' + branch + ' of ' + repo, () => {
      if (!branch.startsWith(run + '/') || !config.github.allow.includes(repo)) throw Error('Not a branch of this run: ' + branch)
      const r = gh.run(['api', '--method', 'DELETE', 'repos/' + repo + '/git/' + ref])
      if (!r.ok) throw Error(r.err.trim())
    }])
  }
}
const script = readFileSync(new URL('clean.sh', import.meta.url), 'utf8')
const scopes = [config.workspaces.devices, config.workspaces.flow].map((id) => {
  if (!/^ws_[a-z0-9_-]+$/i.test(id)) throw Error('missing workspace ID')
  return createHash('sha256').update(id).digest('hex')
})
const clean = (shell, ...more) => {
  const r = command([...shell, run, ...scopes, ...more], { input: script, timeout: 600_000 })
  if (!r.ok) throw Error(r.err.trim() || 'exit code ' + r.code)
  return r.out.split('\n').map((line) => line.trim()).filter(Boolean)
}
for (const [role, { shell }] of Object.entries(config.devices)) {
  if (!shell?.length || (role === 'dv' && config.dv_reset?.length)) continue
  const left = clean(shell)
  if (left.length) plan.push([role + ': ' + left.join('\n    '), () => clean(shell, '--write')])
}
if (config.dv_reset?.length) plan.push(['return the DV machine to its snapshot', () => {
  const r = command(config.dv_reset, { timeout: 600_000 })
  if (!r.ok) throw Error(r.err.trim())
}])

for (const [text, work] of plan) {
  if (write) work()
  console.log((write ? '✓ ' : '· would ') + text)
}
if (write) box.write('reclaimed.json', { at: new Date().toISOString(), links, done: plan.map(([text]) => text) })
console.log(write ? 'The links of this run stay in ' + box.dir + '/reclaimed.json.' : plan.length ? 'Run again with --write to do this.' : 'Nothing of ' + run + ' is left open.')
