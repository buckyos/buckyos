import { spawnSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'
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
const only = rest.find((one) => one.startsWith('--cases'))?.split('=')[1]?.split(',')
const wanted = Object.keys(CASES).filter((one) => !only || only.includes(one))

console.log('Run ' + run + (config.rehearsal ? '  REHEARSAL: ' + config.rehearsal.note : ''))
if (!write) {
  const ready = node('./preflight.mjs')
  console.log('\n· would return the DV machine to its snapshot' + (config.dv_reset?.length ? '' : ' (dv_reset is not set: skipped)'))
  node('./seed.mjs')
  console.log('· would run ' + wanted.join(', ') + ' in a browser against ' + config.zone.host)
  console.log('· would write to ' + config.github.allow.join(' and ') + ' and to nothing else on GitHub')
  console.log('Run again with --run ' + run + ' --write to do this.')
  process.exit(ready ? 0 : 1)
}

const box = archive(config, run)
const launch = { at: new Date().toISOString(), source: command(['git', 'rev-parse', 'HEAD']).out.trim(), changed: command(['git', 'status', '--porcelain', '--untracked-files=no']).out.trim().split('\n').filter(Boolean) }
box.write('launch.json', launch)
let stop = ''
if (config.dv_reset?.length) {
  const done = command(config.dv_reset, { timeout: 600_000 })
  if (!done.ok) stop = 'the DV machine did not return to its snapshot: ' + done.err.trim()
}
for (let i = 0; !stop && !node('./preflight.mjs'); i++) {
  if (i === 5 || !config.dv_reset?.length) stop = 'preflight: ' + box.read('preflight.json').results.filter((one) => !one.ok).map((one) => one.name + ' · ' + one.detail).join('; ')
  else await new Promise((done) => setTimeout(done, 20_000))
}
if (!stop && !node('./seed.mjs', '--write')) stop = 'the Issues and pull requests of this run could not be created'
if (!stop) {
  const env = {
    ...process.env, AIWS_VIBE_CONFIG: config.path, AIWS_VIBE_RUN: run, AIWS_VIBE_LAUNCH: launch.at, BUCKYOS_TEST_ZONE_HOST: config.zone.host, BUCKYOS_TEST_ZONE_ADDRESS: config.zone.address ?? '',
    BUCKYOS_UI_DV_BASE_URL: 'https://' + config.zone.host, PLAYWRIGHT_JSON_OUTPUT_NAME: box.dir + '/playwright.json',
  }
  for (const spec of ['devices', 'vibe-coding']) {
    const mine = wanted.filter((one) => (spec === 'devices') === one.startsWith('K'))
    if (mine.length) spawnSync(process.execPath, ['node_modules/@playwright/test/cli.js', 'test', '-c', 'playwright.dv.config.ts', 'tests/dv/aiworkspace.' + spec + '.spec.ts', '--grep', '^.*\\b(' + mine.join('|') + ') ', '--reporter=line', '--output', box.dir + '/playwright-' + spec], { cwd: desktop, env, stdio: 'inherit' })
  }
}
if (stop) console.log('Blocked: ' + stop)
box.write('stopped.json', { at: new Date().toISOString(), reason: stop || null })
node('./report.mjs')
const cases = JSON.parse(JSON.stringify(box.read('report.json'))).cases
process.exitCode = wanted.every((one) => cases[one].state === 'ran and passed') ? 0 : 1
