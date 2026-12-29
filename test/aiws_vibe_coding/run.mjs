import { spawnSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { checkArchive, selectCases, validatePlan } from './plan.mjs'
import { archive, command, load, newRun, options, runId } from './env.mjs'

const CASES = {
  K01: 'controlled command and resource binding', K02: 'GitHub account and repository status, verified bundle transfer', K03: 'permission, once only, recovery', K04: 'scheduled collection with the window closed',
  V01: 'workspace, configuration, status of OOD1', V02: 'sync, intents, requirement', V03: 'plan and development on two systems', V04: 'device matching and confirmation', V05: 'joint verification and acceptance',
  V06: 'delivery to GitHub', V07: 'pull request Review', V08: 'recovery', V09: 'release candidate', 'second-run': 'every writing step once more',
}
const { config: path, run: given, write, rest } = options()
const config = load(path)
const run = given ? runId(given) : newRun()
const here = (name) => fileURLToPath(new URL(name, import.meta.url))
const node = (script, ...more) => spawnSync(process.execPath, [here(script), '--config', config.path, '--run', run, ...more], { stdio: 'inherit' }).status === 0
const desktop = here('../../src/frame/desktop/')
const wanted = selectCases(Object.keys(CASES), rest)
validatePlan(config, wanted)
const reset = config.dv_reset?.length && wanted.some((one) => ['V05', 'V06', 'V09'].includes(one))
const seed = wanted.some((one) => one === 'V02' || one === 'V07')

console.log('Run ' + run + (config.rehearsal ? '  REHEARSAL: ' + config.rehearsal.note : ''))
if (!write) {
  const ready = node('./preflight.mjs')
  if (reset) console.log('· would return the DV machine to its snapshot')
  if (seed) node('./seed.mjs')
  console.log('· would run ' + wanted.join(', ') + ' in a browser against ' + config.zone.host)
  console.log('· GitHub writes are restricted to ' + config.github.allow.join(' and '))
  console.log('Run again with --run ' + run + ' --write to do this.')
  process.exit(ready ? 0 : 1)
}

const box = archive(config, run)
checkArchive(config, box, wanted)
const launch = { wanted, at: new Date().toISOString(), source: command(['git', 'rev-parse', 'HEAD']).out.trim(), changed: command(['git', 'status', '--porcelain', '--untracked-files=no']).out.trim().split('\n').filter(Boolean) }
box.write('launch.json', launch)
function preflight() {
  if (node('./preflight.mjs')) return []
  const results = box.has('preflight.json') ? box.read('preflight.json') : null
  const failed = results?.at >= launch.at && results.results.filter((one) => !one.ok)
  return failed?.length ? failed : [{ name: 'preflight', detail: 'could not finish the checks' }]
}

const reason = (issues) => issues.map((one) => one.name + ' · ' + one.detail).join('; ')
let stop = reason(preflight())
if (!stop && reset) {
  const done = command(config.dv_reset, { timeout: 600_000 })
  if (!done.ok) stop = 'the DV machine did not return to its snapshot: ' + done.err.trim()
  else {
    for (let i = 0; ; i++) {
      const failed = preflight()
      stop = reason(failed)
      if (!stop || i === 5 || failed.some((one) => one.name !== 'device dv' || !/offline|connection (?:refused|closed|reset|timed out)|no route to host/i.test(one.detail))) break
      await new Promise((done) => setTimeout(done, 20_000))
    }
  }
}
if (!stop) {
  const env = {
    ...process.env, AIWS_VIBE_CONFIG: config.path, AIWS_VIBE_RUN: run, AIWS_VIBE_LAUNCH: launch.at, BUCKYOS_TEST_ZONE_HOST: config.zone.host, BUCKYOS_TEST_ZONE_ADDRESS: config.zone.address ?? '',
    BUCKYOS_UI_DV_BASE_URL: 'https://' + config.zone.host, PLAYWRIGHT_JSON_OUTPUT_NAME: box.dir + '/playwright.json',
  }
  for (const spec of ['devices', 'vibe-coding']) {
    const mine = wanted.filter((one) => (spec === 'devices') === one.startsWith('K'))
    if (!mine.length) continue
    if (spec === 'vibe-coding' && seed && !node('./seed.mjs', '--write')) {
      stop = 'the Issues and pull requests of this run could not be created'
      break
    }
    const status = spawnSync(process.execPath, ['node_modules/@playwright/test/cli.js', 'test', '-c', 'playwright.dv.config.ts', 'tests/dv/aiworkspace.' + spec + '.spec.ts', '--grep', '^.*\\b(' + mine.join('|') + ') ', '--reporter=line', '--output', box.dir + '/playwright-' + spec], { cwd: desktop, env, stdio: 'inherit' }).status
    if (status !== 0) {
      stop = 'Playwright failed for ' + spec
      break
    }
  }
}
if (stop) console.log('Blocked: ' + stop)
box.write('stopped.json', { at: new Date().toISOString(), reason: stop || null })
if (!node('./report.mjs')) process.exit(1)
const report = box.read('report.json')
const passed = wanted.every((one) => report.cases[one].state === 'ran and passed')
const full = wanted.length === Object.keys(CASES).length && !config.rehearsal
process.exitCode = !stop && passed && (!full || report.counts_as_acceptance) ? 0 : 1
