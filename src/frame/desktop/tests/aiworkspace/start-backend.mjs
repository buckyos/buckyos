// Builds and runs the real `aiworkspace` backend in standalone mode for the e2e suite:
// a temporary data folder, static test identities, the port given by AIWS_E2E_BACKEND_PORT.
// Objects live in a standalone nfs-server (port AIWS_E2E_NDM_PORT) that declares the service's
// buckets (`--bucket-specs`, the same as `buckyos_api::aiworkspace_bucket_decls`): the Desktop
// uploads into it through NDM and reads downloads from its `/bucket/v1` data plane.
import { execFileSync, spawn } from 'node:child_process'
import { copyFileSync, mkdtempSync, mkdirSync, rmSync, writeFileSync, existsSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { createServer } from 'node:net'
import { startMockLlm } from './mock-llm.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const workspace = resolve(here, '../../../..') // buckyos/src
const port = process.env.AIWS_E2E_BACKEND_PORT
if (!port) throw new Error('AIWS_E2E_BACKEND_PORT is not set (run through playwright.aiworkspace.config.ts)')

let binary = process.env.AIWS_BIN
if (!binary) {
  execFileSync('cargo', ['build', '-p', 'aiworkspace'], { cwd: workspace, stdio: 'inherit' })
  const metadata = JSON.parse(execFileSync('cargo', ['metadata', '--format-version', '1', '--no-deps'], { cwd: workspace, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 }))
  binary = join(metadata.target_directory, 'debug', 'aiworkspace')
}
if (!existsSync(binary)) throw new Error(`aiworkspace binary not found: ${binary}`)

const root = mkdtempSync(join(tmpdir(), 'aiws-e2e-'))
const data = process.env.AIWS_E2E_DATA ?? join(root, 'data')
// a folder of the caller's, which it may change before it asks for a restart (test/aiws_vibe_coding/preinstall.test.mjs)
const preinstalled = process.env.AIWS_E2E_PREINSTALLED ?? join(root, 'preinstalled')
mkdirSync(preinstalled, { recursive: true })
const packagePath = process.env.AIWS_E2E_PIKG
const expectedVersion = process.env.AIWS_E2E_PACKAGE_VERSION
if (packagePath || expectedVersion) {
  if (!packagePath || !expectedVersion) throw new Error('Set both AIWS_E2E_PIKG and AIWS_E2E_PACKAGE_VERSION')
  const packageCopy = join(preinstalled, 'fixture.pikg')
  copyFileSync(packagePath, packageCopy)
  const app = JSON.parse(execFileSync('python3', ['-c', 'import sys,zipfile; print(zipfile.ZipFile(sys.argv[1]).read("APPDOC.json").decode())', packageCopy], { encoding: 'utf8' }))
  if (app.app_type !== 'aiws' || app.version !== expectedVersion) throw new Error(`Expected AIWS package ${expectedVersion}, got ${app.name} ${app.version}`)
}
let nfsBinary = process.env.NFS_BIN
if (!nfsBinary) {
  execFileSync('cargo', ['build', '-p', 'nfs_server'], { cwd: workspace, stdio: 'inherit' })
  const metadata = JSON.parse(execFileSync('cargo', ['metadata', '--format-version', '1', '--no-deps'], { cwd: workspace, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 }))
  nfsBinary = join(metadata.target_directory, 'debug', 'nfs_server')
}
const ndmBase = `http://127.0.0.1:${process.env.AIWS_E2E_NDM_PORT}`
const store = join(root, 'named-store')
// the Zone's files: `/home/<user>/…` of NFSP is `<zone>/home/<user>/…`, which aiworkspace reads as its `--zone-root` (a
// mounted directory, a Zone Source)
const zone = process.env.AIWS_E2E_ZONE ?? join(root, 'zone')
const exported = join(zone, 'home')
mkdirSync(exported, { recursive: true })
const storeConfig = join(root, 'named-store.json')
writeFileSync(storeConfig, JSON.stringify({ stores: [{ path: store }] }))
const bucketSpecs = join(root, 'bucket-specs.json')
writeFileSync(bucketSpecs, JSON.stringify({
  aiworkspace: {
    storage_quota_mib: 16384,
    buckets: {
      assets: { kind: 'data', data_policy: 'app_data', scope: 'user' },
      objects: { kind: 'data', data_policy: 'app_data', scope: 'user' },
      exports: { kind: 'data', data_policy: 'temp', scope: 'user', default_ttl_days: 7 },
      library: { kind: 'data', data_policy: 'app_data', scope: 'user' },
    },
  },
}))
const nfs = spawn(nfsBinary, ['--data-dir', join(root, 'nfs'), '--export', `home=${exported}`, '--named-store', store, '--bucket-specs', bucketSpecs, '--listen', `127.0.0.1:${process.env.AIWS_E2E_NDM_PORT}`, '--log-level', 'warn'], { stdio: 'inherit' })
const auth = process.env.AIWS_E2E_AUTH ?? join(root, 'tokens.json')
// a Limited account (restricted session) and an External DID stand for the hybrid SSO visitors (entries.spec.ts); alice's
// Agent is the MessageHub mock's own one, which "使用我的 Agent" hands a run to (wish.spec.ts)
writeFileSync(auth, JSON.stringify({
  tokens: {
    'tok-alice': { principal: 'alice', auth_method: 'password' },
    'tok-hiker': { principal: 'hiker', did: 'did:bns:hiker', auth_method: 'password' },
    'tok-foot': { principal: 'foot', did: 'did:bns:foot', auth_method: 'password' },
    // alice's command line (`buckyos` CLI signed in with her private key), a Zone administrator: the only caller that installs a .pikg directly (XW6)
    'tok-alice-cli': { principal: 'alice', app_id: 'system:buckycli', admin: true, auth_method: 'assertion' },
    'tok-coder': { principal: 'did:buckyos:agent:codeassistant', class: 'agent', owner: 'alice', app_id: 'codeassistant.test.buckyos.io' },
    'tok-bob': { principal: 'bob', auth_method: 'password' },
    // no administrator, with two Agents of which one only reads (device-macros.spec.ts)
    'tok-dana': { principal: 'dana', auth_method: 'password' },
    'tok-dana-builder': { principal: 'did:buckyos:agent:builder', class: 'agent', owner: 'dana', app_id: 'builder.test.buckyos.io' },
    'tok-dana-reader': { principal: 'did:buckyos:agent:reader', class: 'agent', owner: 'dana', app_id: 'reader.test.buckyos.io', agent_read_only: true },
    'tok-lim': { principal: 'acme-c1', restricted: true, auth_method: 'password' },
    'tok-ext': { principal: 'did:bns:carol', class: 'external', auth_method: 'did_federation' },
  },
  sso: { self_register_enabled: true, did_login_enabled: false },
}))
// wish runs talk to a scripted OpenAI-compatible model (许愿格 §16.1: controlled model returns)
// the port is chosen by playwright.aiworkspace.config.ts: the local executor spec reaches the same model from the browser
const llmPort = process.env.AIWS_E2E_LLM_PORT ?? await new Promise((resolvePort) => { const s = createServer().listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => resolvePort(p)) }) })
const llm = startMockLlm(llmPort)
const wishConfig = join(root, 'wish.json')
writeFileSync(wishConfig, JSON.stringify({ provider: { type: 'openai', base_url: `http://127.0.0.1:${llmPort}/v1`, api_key_env: 'AIWS_E2E_LLM_KEY' }, analyze_model: 'scripted', execute_model: 'scripted', map_model: 'scripted', program_timeout_secs: 60 }))
const env = { ...process.env, AIWS_E2E_LLM_KEY: 'e2e' }
// a local run whose browser went away is interrupted within seconds (the browser heartbeats at a third of the lease)
env.AIWS_RUN_LEASE_MS ??= '6000'
// a session's voice (第四期规划 §7.3.1): any free UDP port on loopback, short segments for the replay specs
env.AIWS_MEDIA_PORT ??= '0'
env.AIWS_MEDIA_HOSTS ??= '127.0.0.1'
env.AIWS_VOICE_SEGMENT_MS ??= '1000'
delete env.AIWS_FAILPOINT
// workspace pages live on `aiws-<label>.localhost:<dev server port>` (T4-8): the dev server serves aiws.html there
const publicBase = process.env.AIWS_E2E_PUBLIC_BASE ? ['--public-base', process.env.AIWS_E2E_PUBLIC_BASE] : []
// The suite builds its production print renderer while this service starts. It is read when a print package is requested.
const webDir = process.env.AIWS_E2E_WEB ?? resolve(here, '../../dist')
const web = ['--web', webDir]
const agents = process.env.AIWS_E2E_AGENT_PORT ? ['--agent-gateway', `http://127.0.0.1:${process.env.AIWS_E2E_AGENT_PORT}/kapi`] : []
const startService = () => spawn(binary, ['--data-dir', data, '--listen', `127.0.0.1:${port}`, '--auth-file', auth, '--preinstalled', preinstalled, '--fixture-sources', '--wish-config', wishConfig, '--nfs-server', ndmBase, '--named-store-config', storeConfig, '--zone-root', zone, ...publicBase, ...web, ...agents, '--log-level', 'warn'], { stdio: 'inherit', env })

let child = startService()
let stopping = false
const stop = () => {
  if (stopping) return
  stopping = true
  child.kill('SIGKILL')
  nfs.kill('SIGKILL')
  llm.close()
  try { rmSync(root, { recursive: true, force: true }); rmSync(zone, { recursive: true, force: true }); rmSync(data, { recursive: true, force: true }); rmSync(auth, { force: true }) } catch { /* best effort */ }
}
const exited = code => {
  if (!stopping) { stop(); process.exit(code || 1) }
}
child.on('exit', exited)
if (process.send) {
  process.on('disconnect', stop)
  process.on('message', message => {
    if (message !== 'restart' || stopping) return
    child.off('exit', exited)
    child.once('exit', () => {
      if (stopping) return
      child = startService()
      child.on('exit', exited)
      process.send('restarted')
    })
    child.kill('SIGTERM')
  })
}
for (const signal of ['SIGTERM', 'SIGINT', 'SIGHUP']) process.on(signal, () => { stop(); process.exit(0) })
process.on('exit', stop)
