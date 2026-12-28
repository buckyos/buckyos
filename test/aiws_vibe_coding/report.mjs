import { archive, load, options, runId } from './env.mjs'

const { config: path, run: given } = options()
const config = load(path)
const run = runId(given)
const box = archive(config, run)
const read = (name, none) => (box.has(name) ? box.read(name) : none)
const preflight = read('preflight.json', { results: [] })
const stopped = read('stopped.json', { reason: null })
const seed = read('seed.json', {})
const flow = read('state.json', {})
const devices = read('devices-state.json', {})
const runs = [...read('devices-runs.json', []), ...read('flow-runs.json', [])]
const github = read('flow-github.json', {})
const reclaimed = read('reclaimed.json', null)
const launch = read('launch.json', null)

const NAMES = ['K01', 'K02', 'K03', 'K04', 'V01', 'V02', 'V03', 'V04', 'V05', 'V06', 'V07', 'V08', 'V09', 'second-run']
const seen = { ...devices.cases, ...flow.cases }
let failed = ''
const cases = Object.fromEntries(NAMES.map((name) => {
  const current = seen[name]
  const one = launch?.wanted?.includes(name) && current?.launch !== launch.at ? null : current
  if (one?.result === 'passed') return [name, { state: 'ran and passed', at: one.at, seconds: one.seconds }]
  if (one && one.result !== 'skipped') {
    failed = name
    return [name, { state: 'ran and failed', at: one.at, seconds: one.seconds }]
  }
  if (stopped.reason) return [name, { state: 'blocked', reason: stopped.reason }]
  return [name, failed && failed[0] === name[0] ? { state: 'not run', reason: failed + ' failed first' } : { state: 'not run' }]
}))
const steps = runs.flatMap((one) => (one.steps ?? []).filter((step) => step.kind === 'command').map((step) => ({ run_id: one.run_id, macro: one.wish_id, op_id: step.op_id, device: step.device, action: step.action, version: step.version, resource: step.target, duration_ms: step.duration_ms, state: step.state, started_at: step.started_at })))
const counts = new Map()
for (const one of steps) counts.set(one.op_id, (counts.get(one.op_id) ?? 0) + 1)
const twice = [...counts].filter(([, count]) => count > 1)
const recorded = steps.length > 0 && steps.every((one) => one.op_id && one.action && one.resource && one.version) && !twice.length
const passed = Object.values(cases).every((one) => one.state === 'ran and passed')
const whole = Boolean(launch) && NAMES.every((name) => seen[name]?.launch === launch.at)
const source = launch ? launch.source + (launch.changed.length ? ' with uncommitted changes in ' + launch.changed.length + ' files' : '') : 'unknown'
const report = {
  run, at: new Date().toISOString(), counts_as_acceptance: !stopped.reason && !config.rehearsal && passed && whole && recorded, in_one_go: whole, rehearsal: config.rehearsal?.note ?? null,
  source, zone: config.zone.host, environment: preflight.results, cases, stopped: stopped.reason,
  workspaces: { devices: devices.workspace_id, flow: flow.workspace_id }, started_by: flow.started_by, requirements: [flow.need, flow.second?.need, flow.drills?.need].filter(Boolean), versions: { ...devices.versions, ...flow.versions },
  grants: { devices: devices.approvals, flow: flow.approvals }, seed, heads: flow.heads, delivered: flow.delivered, review: flow.review, release: flow.release, recovery: { restarted: flow.restarted, drills: flow.drills }, second_run: flow.again,
  github, runs: runs.map((one) => ({ run_id: one.run_id, macro: one.wish_id, state: one.state, created_at: one.created_at, error: one.error })), operations: steps, operations_seen_twice: twice, reclaimed,
}
box.write('report.json', report)

const table = (head, rows) => ['| ' + head.join(' | ') + ' |', '|' + head.map(() => ' --- ').join('|') + '|', ...rows.map((row) => '| ' + row.map((cell) => String(cell ?? '').replaceAll('|', '\\|').replaceAll('\n', ' ')).join(' | ') + ' |')].join('\n')
const links = [...Object.values(seed).flatMap((one) => (one?.url ? [one.url] : [])), ...['app', 'sdk'].flatMap((alias) => [...(github[alias]?.issues ?? []), ...(github[alias]?.pulls ?? [])].map((one) => one.url + '  ' + one.state + (one.sha ? '  ' + one.sha : '')))]
box.write('report.md', [
  '# ' + run,
  config.rehearsal ? '**Rehearsal** ' + config.rehearsal.note : report.counts_as_acceptance ? 'Every case ran and passed in one go.' : passed && !recorded ? 'The operation log contains missing or duplicate records.' : passed ? 'The cases passed in separate runs.' : 'Acceptance is incomplete. See the cases below.',
  stopped.reason ? 'Blocked: ' + stopped.reason : '',
  table(['Case', 'State', 'Seconds', 'Reason'], Object.entries(cases).map(([name, one]) => [name, one.state, one.seconds, one.reason])),
  '## Environment\n\nSource ' + source + ', Zone ' + config.zone.host + '\n\n' + table(['Check', 'Passed', 'Detail'], preflight.results.map((one) => [one.name, one.ok ? 'yes' : 'no', one.detail])),
  '## Workspace\n\n' + table(['What', 'Value'], [['device macros', devices.workspace_id], ['workbench', flow.workspace_id], ['started by', flow.started_by], ['requirements', report.requirements.join(', ')], ['macro versions', Object.entries(report.versions).map(([id, version]) => id + ' ' + version).join(', ')], ['final commits', JSON.stringify(flow.heads ?? {})]]),
  '## GitHub\n\n' + [...new Set(links)].map((one) => '- ' + one).join('\n'),
  '## Grant changes\n\n```json\n' + JSON.stringify(report.grants, null, 2) + '\n```',
  '## Device operations\n\n' + steps.length + ' operations, ' + twice.length + ' seen twice\n\n' + table(['Run', 'Macro', 'Operation ID', 'Device', 'Command and contract', 'Resource', 'Milliseconds', 'State', 'Started'], steps.map((one) => [one.run_id, one.macro, one.op_id, one.device, one.action + '@' + one.version, one.resource, one.duration_ms, one.state, one.started_at])),
  '## Second run\n\n```json\n' + JSON.stringify(flow.again ?? null, null, 1) + '\n```',
  '## Reclaim\n\n`node test/aiws_vibe_coding/reclaim.mjs --config ' + config.path + ' --run ' + run + ' --write`' + (reclaimed ? '\n\nDone at ' + reclaimed.at : '\n\nNot done yet.'),
].filter(Boolean).join('\n\n'))
console.log(Object.entries(cases).map(([name, one]) => name + '  ' + one.state + (one.reason ? '  ' + one.reason : '')).join('\n') + '\nThe report is in ' + box.dir + '/report.md')
