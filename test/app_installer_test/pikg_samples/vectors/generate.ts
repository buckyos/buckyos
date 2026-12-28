// Shared PIKG vectors (F6/D3): one small valid package per type and a set of packages both readers must refuse.
// A model App has no .pikg: model_apps.json lists its sample (feed item, cydir closure, the weight file) instead.
// The TypeScript test (buckyos-websdk cli/tests/pikg_vectors_test.ts) and the Rust test (buckyos-api) read
// vectors.json and check every file.
//
// Regenerate on Linux x86_64 with a built websdk next to this repository (`pnpm run build` there), from this
// directory:
//   deno run -A --config ../../../../../buckyos-websdk/cli/deno.json generate.ts
import '../../../../../buckyos-websdk/cli/tests/setup.ts'
import { pikg } from 'buckyos/node'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { BuckyOSToolApplication, type ToolStdio } from '../../../../../buckyos-websdk/cli/core/app.ts'

const HERE = dirname(fileURLToPath(import.meta.url))
const NOW = 1_800_000_000
const KEY = await Deno.readTextFile(join(HERE, 'test-signer.pem'))
const PYTHON_TOOLS = join(HERE, '..', '..', '..', '..', 'src', 'tools')
const PAPER = join(PYTHON_TOOLS, 'buckyos-agent', 'aiws-packages', 'paper')
/** The smaller template of the paper package, a real snapshot the AI Workspace library accepts. */
const TEMPLATE = 'season'
const PACK_PAPER = [
  'import json, pathlib, sys',
  'sys.path.insert(0, sys.argv[1])',
  'from finish_agent_tools_copy import _bundle, pack_aiws',
  'source = pathlib.Path(sys.argv[2])',
  'app = json.loads((source / "app.json").read_text(encoding="utf-8"))',
  'pathlib.Path(sys.argv[3]).write_bytes(pack_aiws(app, _bundle(source), int(sys.argv[4]))[1])',
].join('\n')

/** Put the paper package's template into a bundle, listed under `category`; `only` drops the bundle's controls. */
async function withTemplate(bundle: string, category: string, only: boolean): Promise<void> {
  const paperManifest = JSON.parse(await Deno.readTextFile(join(PAPER, 'aiws-manifest.json')))
  const item = paperManifest.workspace_templates.find((template: { id: string }) => template.id === TEMPLATE)
  await copyTree(join(PAPER, 'templates', TEMPLATE), join(bundle, 'templates', TEMPLATE))
  const manifestPath = join(bundle, 'aiws-manifest.json')
  const manifest = JSON.parse(await Deno.readTextFile(manifestPath))
  const { meta: _meta, ...template } = item
  await Deno.writeTextFile(manifestPath, JSON.stringify({
    ...manifest,
    manifest_version: paperManifest.manifest_version,
    ...(only ? { controls: [], host_api: {} } : {}),
    workspace_templates: [{ ...template, category, title: 'Season canvas' }],
  }, null, 2))
}

async function copyTree(from: string, to: string): Promise<void> {
  await Deno.mkdir(to, { recursive: true })
  for await (const entry of Deno.readDir(from)) {
    if (entry.isDirectory) await copyTree(join(from, entry.name), join(to, entry.name))
    else await Deno.copyFile(join(from, entry.name), join(to, entry.name))
  }
}
const SIGNER = 'did:bns:pikg-test-signer'

interface Vector {
  file: string
  expect: 'accept' | 'reject'
  stage?: string
  app_type: string
  signed?: boolean
  signer_did?: string
  public_key?: string
  app_doc_object_id?: string
  pikg_digest?: string
  note: string
}

class Io implements ToolStdio {
  out = ''
  stdout(value: string) {
    this.out += value
    return Promise.resolve()
  }
  stderr() {
    return Promise.resolve()
  }
  readStdin() {
    return Promise.resolve('')
  }
  take() {
    const value = JSON.parse(this.out)
    this.out = ''
    return value
  }
}

const work = await Deno.makeTempDir({ prefix: 'pikg-vectors-' })
const OUT = join(work, 'vectors')
await Deno.mkdir(OUT)
const vectors: Vector[] = []

async function cli(project: string, args: string[]): Promise<Record<string, unknown>> {
  const io = new Io()
  const app = new BuckyOSToolApplication({
    cwd: project,
    homeDir: join(work, 'home'),
    environment: { HOME: join(work, 'home') },
    stdio: io,
    pikg: { now: () => NOW },
  })
  const code = await app.run(args)
  const envelope = io.take()
  if (code !== 0) throw new Error(`${args.join(' ')}: ${JSON.stringify(envelope.error)}`)
  return envelope.data
}

/** init (with `prepare` run on the project before the build), build, pack: the packed file. */
async function project(
  name: string,
  owner: string,
  kind: string,
  source: string,
  prepare?: (dir: string) => Promise<void>,
): Promise<string> {
  const dir = join(work, name)
  await Deno.mkdir(dir, { recursive: true })
  await cli(dir, ['--non-interactive', 'pikg', 'init', '.', '--name', name, '--owner', owner, '--kind', kind, '--source', source])
  await prepare?.(dir)
  const built = await cli(dir, ['pikg', 'build'])
  const packed = await cli(dir, ['pikg', 'pack', String(built.dist_dir)])
  return String(packed.pikg_path)
}

async function accept(file: string, path: string, note: string): Promise<Uint8Array> {
  const bytes = await Deno.readFile(path)
  await Deno.writeFile(join(OUT, file), bytes)
  const info = await pikg.inspectPikgBytes(bytes)
  vectors.push({
    file,
    expect: 'accept',
    app_type: info.app.app_type,
    signed: info.signature !== null,
    ...(info.signature ? { signer_did: info.signature.signer_did, public_key: info.signature.public_key } : {}),
    app_doc_object_id: info.app.app_doc_object_id,
    pikg_digest: info.pikg_digest,
    note,
  })
  return bytes
}

async function reject(file: string, appType: string, stage: string, bytes: Uint8Array, note: string): Promise<void> {
  try {
    await pikg.inspectPikgBytes(bytes)
  } catch (error) {
    const failure = error as { name?: string; stage?: string; message?: string }
    if (!pikg.isPikgError(error) || failure.stage !== stage) {
      throw new Error(`${file}: expected stage ${stage}, got ${failure.name} ${failure.stage} ${failure.message}`)
    }
    await Deno.writeFile(join(OUT, file), bytes)
    vectors.push({ file, expect: 'reject', stage, app_type: appType, note })
    return
  }
  throw new Error(`${file}: the reader accepted it`)
}

interface RawEntry {
  name: string
  bytes: Uint8Array
  deflate?: boolean
}

async function entriesOf(bytes: Uint8Array): Promise<RawEntry[]> {
  const archive = await pikg.openZipSource(pikg.bytesSource(bytes), pikg.MAX_PIKG_DIR_ENTRIES)
  const out: RawEntry[] = []
  for (const entry of archive.entries) out.push({ name: entry.name, bytes: await pikg.readZipEntry(archive, entry, entry.size) })
  return out
}

/** A ZIP written as is: duplicate and unsafe names allowed, entries stored unless `deflate`. */
async function zip(entries: RawEntry[]): Promise<Uint8Array> {
  const parts: Uint8Array[] = []
  const central: Uint8Array[] = []
  let offset = 0
  for (const entry of entries) {
    const name = new TextEncoder().encode(entry.name)
    const data = entry.deflate
      ? new Uint8Array(await new Response(new Blob([new Uint8Array(entry.bytes)]).stream().pipeThrough(new CompressionStream('deflate-raw'))).arrayBuffer())
      : entry.bytes
    const crc = pikg.crc32(entry.bytes)
    const local = new Uint8Array(30 + name.length)
    const lv = new DataView(local.buffer)
    lv.setUint32(0, 0x04034b50, true)
    lv.setUint16(4, 20, true)
    lv.setUint16(6, 0x0800, true)
    lv.setUint16(8, entry.deflate ? 8 : 0, true)
    lv.setUint32(14, crc, true)
    lv.setUint32(18, data.length, true)
    lv.setUint32(22, entry.bytes.length, true)
    lv.setUint16(26, name.length, true)
    local.set(name, 30)
    const record = new Uint8Array(46 + name.length)
    const cv = new DataView(record.buffer)
    cv.setUint32(0, 0x02014b50, true)
    cv.setUint16(4, (3 << 8) | 20, true)
    cv.setUint16(6, 20, true)
    cv.setUint16(8, 0x0800, true)
    cv.setUint16(10, entry.deflate ? 8 : 0, true)
    cv.setUint32(16, crc, true)
    cv.setUint32(20, data.length, true)
    cv.setUint32(24, entry.bytes.length, true)
    cv.setUint16(28, name.length, true)
    cv.setUint32(38, 0o100644 << 16, true)
    cv.setUint32(42, offset, true)
    record.set(name, 46)
    parts.push(local, data)
    central.push(record)
    offset += local.length + data.length
  }
  const centralSize = central.reduce((sum, record) => sum + record.length, 0)
  const end = new Uint8Array(22)
  const ev = new DataView(end.buffer)
  ev.setUint32(0, 0x06054b50, true)
  ev.setUint16(8, entries.length, true)
  ev.setUint16(10, entries.length, true)
  ev.setUint32(12, centralSize, true)
  ev.setUint32(16, offset, true)
  return pikg.concat([...parts, ...central, end])
}

const json = (value: unknown) => new TextEncoder().encode(`${JSON.stringify(value, null, 2)}\n`)
const parse = (bytes: Uint8Array) => JSON.parse(new TextDecoder().decode(bytes))
const replace = (entries: RawEntry[], name: string, bytes: Uint8Array) => entries.map((entry) => entry.name === name ? { ...entry, bytes } : entry)
const without = (entries: RawEntry[], name: string) => entries.filter((entry) => entry.name !== name)
const signed = async (entries: RawEntry[], appDoc: Record<string, unknown>): Promise<RawEntry[]> => {
  const jwt = await pikg.signAppDoc(appDoc, KEY, SIGNER)
  const at = entries.findIndex((entry) => entry.name === 'PACKAGE_META.json')
  return [...entries.slice(0, at), { name: 'APPDOC.jwt', bytes: new TextEncoder().encode(jwt) }, ...entries.slice(at)]
}

try {
  // ---- accepted: one per type ----
  const web = await accept('web.pikg', await project('vweb', 'did:bns:alice', 'static-web', './site', async (dir) => {
    await Deno.mkdir(join(dir, 'site'), { recursive: true })
    await Deno.writeTextFile(join(dir, 'site', 'index.html'), '<h1>vector</h1>\n')
  }), 'web: static site, sub package web')
  await accept('dapp-script.pikg', await project('vscript', 'did:bns:alice', 'script', './script', async (dir) => {
    await Deno.mkdir(join(dir, 'script'), { recursive: true })
    await Deno.writeTextFile(join(dir, 'script', 'buckyos_script.json'), JSON.stringify({ entry: 'main.py' }))
    await Deno.writeTextFile(join(dir, 'script', 'main.py'), 'print("vector")\n')
  }), 'dapp: script sub package (no docker)')
  await accept('agent-template.pikg', await project('vagent', 'did:bns:alice', 'agent', './agent'), 'agent template: the `pikg init --kind agent` skeleton')
  await accept('agent-skills.pikg', await project('vskills', 'did:bns:alice', 'agent-skills', './skills'), 'agent_skills: one work skill')
  const controls = await accept('aiws-controls.pikg', await project('vcontrols', 'did:bns:alice', 'aiws-controls', './aiws'), 'aiws: one declarative control')
  await accept('aiws-templates.pikg', await project('vtemplates', 'did:bns:alice', 'aiws-controls', './aiws', async (dir) => {
    await Deno.remove(join(dir, 'aiws', 'controls'), { recursive: true })
    await withTemplate(join(dir, 'aiws'), 'canvas', true)
  }), `aiws: templates only, no control: the ${TEMPLATE} template of the paper package as a canvas template`)
  await accept('ext-tools.pikg', await project('vtools', 'did:bns:alice', 'ext-tools', '.'), 'ext_tools: one linux-x86_64 payload with one command')
  const dirPackage = await accept('aiws-dir.pikg', await project('vdir', 'did:bns:alice', 'aiws-controls', './aiws', async (dir) => {
    await withTemplate(join(dir, 'aiws'), 'canvas', false)
    const path = join(dir, 'dapp_meta', 'pikg.json')
    const meta = JSON.parse(await Deno.readTextFile(path))
    meta.sub_pkgs.aiws.format = 'dir'
    await Deno.writeTextFile(path, JSON.stringify(meta, null, 2))
  }), `aiws with a dir sub package (objects/ and chunks/): a declarative control and the ${TEMPLATE} template`)
  const paper = join(work, 'paper.pikg')
  const packed = new Deno.Command('python3', {
    args: ['-I', '-c', PACK_PAPER, PYTHON_TOOLS, PAPER, paper, String(NOW)],
    stdout: 'inherit',
    stderr: 'inherit',
  }).outputSync()
  if (!packed.success) throw new Error('pack_aiws of the paper package failed')
  await accept('paper-python.pikg', paper, 'aiws paper package (templates only, category paper) as the Python writer pack_aiws (src/tools/finish_agent_tools_copy.py) packs it')

  const webEntries = await entriesOf(web)
  const webDoc = parse(webEntries.find((entry) => entry.name === 'APPDOC.json')!.bytes)
  const signedWeb = await zip(await signed(webEntries, webDoc))
  await Deno.writeFile(join(work, 'signed.pikg'), signedWeb)
  await accept('signed.pikg', join(work, 'signed.pikg'), `web signed by ${SIGNER} with test-signer.pem: APPDOC.json + APPDOC.jwt, same app_doc_object_id as web.pikg`)
  await Deno.writeFile(join(work, 'signed-jwt-only.pikg'), await zip(without(await signed(webEntries, webDoc), 'APPDOC.json')))
  await accept('signed-jwt-only.pikg', join(work, 'signed-jwt-only.pikg'), 'web with APPDOC.jwt and no APPDOC.json')
  const proof = { content_id: String(vectors[0].app_doc_object_id), curator: 'did:bns:bob', rank: 50, iat: NOW, exp: NOW + 3600 }
  const proofId = pikg.namedObjectId('cyinc', proof)
  await Deno.writeFile(join(work, 'attached-object.pikg'), await zip([...webEntries, { name: `objects/${proofId}.json`, bytes: new TextEncoder().encode(pikg.canonicalObjectJson(proof)) }]))
  await accept('attached-object.pikg', join(work, 'attached-object.pikg'), 'web with an attached object (objects/ outside every closure): kept, not used')
  await Deno.writeFile(join(work, 'unknown-entry.pikg'), await zip([...webEntries, { name: 'extra/notes.txt', bytes: new TextEncoder().encode('ignored\n') }]))
  await accept('unknown-entry.pikg', join(work, 'unknown-entry.pikg'), 'web with an entry no reader knows: ignored (T0-1)')

  // ---- rejected ----
  const signedEntries = await entriesOf(signedWeb)
  const jwt = new TextDecoder().decode(signedEntries.find((entry) => entry.name === 'APPDOC.jwt')!.bytes)
  const [head, body, sig] = jwt.split('.')
  const flipped = sig.slice(0, 20) + (sig[20] === 'A' ? 'B' : 'A') + sig.slice(21)
  await reject('reject-bad-signature.pikg', 'web', 'signature', await zip(replace(signedEntries, 'APPDOC.jwt', new TextEncoder().encode(`${head}.${body}.${flipped}`))), 'APPDOC.jwt signature does not verify')
  const otherDoc = { ...webDoc, show_name: 'Other' }
  const otherJwt = await pikg.signAppDoc(otherDoc, KEY, SIGNER)
  await reject('reject-claims-differ.pikg', 'web', 'signature', await zip(replace(signedEntries, 'APPDOC.jwt', new TextEncoder().encode(otherJwt))), 'APPDOC.jwt is validly signed but its claims are not APPDOC.json')
  const header = (value: Record<string, unknown>) => btoa(JSON.stringify(value)).replaceAll('+', '-').replaceAll('/', '_').replaceAll('=', '')
  const jwk = JSON.parse(atob(head.replaceAll('-', '+').replaceAll('_', '/'))).jwk
  await reject('reject-jwt-no-jwk.pikg', 'web', 'signature', await zip(replace(signedEntries, 'APPDOC.jwt', new TextEncoder().encode(`${header({ alg: 'EdDSA', kid: SIGNER })}.${body}.${sig}`))), 'APPDOC.jwt header carries no jwk')
  await reject('reject-jwt-kid-not-did.pikg', 'web', 'signature', await zip(replace(signedEntries, 'APPDOC.jwt', new TextEncoder().encode(`${header({ alg: 'EdDSA', kid: 'pikg-test-signer', jwk })}.${body}.${sig}`))), 'APPDOC.jwt kid is not a DID')
  await reject('reject-jwt-alg.pikg', 'web', 'signature', await zip(replace(signedEntries, 'APPDOC.jwt', new TextEncoder().encode(`${header({ alg: 'HS256', kid: SIGNER, jwk })}.${body}.${sig}`))), 'APPDOC.jwt is not EdDSA')

  const dirEntries = await entriesOf(dirPackage)
  const chunks = dirEntries.filter((entry) => entry.name.startsWith('chunks/'))
  const fileObject = dirEntries.find((entry) => entry.name.startsWith('objects/cyfile:'))!
  await reject('reject-dir-missing-chunk.pikg', 'aiws', 'dir', await zip(without(dirEntries, chunks[0].name)), 'dir closure names a chunk the package does not carry')
  const strayBytes = new TextEncoder().encode('stray chunk\n')
  const strayId = pikg.mixChunkId(strayBytes.length, pikg.sha256Hex(strayBytes))
  await reject('reject-dir-stray-chunk.pikg', 'aiws', 'dir', await zip([...dirEntries, { name: `chunks/${strayId}`, bytes: strayBytes }]), 'a chunks/ entry belongs to no dir closure')
  await reject('reject-dir-missing-object.pikg', 'aiws', 'dir', await zip(without(dirEntries, fileObject.name)), 'dir closure names a FileObject the package does not carry')
  const tampered = chunks[0].bytes.slice()
  tampered[0] ^= 1
  await reject('reject-dir-chunk-hash.pikg', 'aiws', 'content', await zip(replace(dirEntries, chunks[0].name, tampered)), 'a chunk whose bytes do not hash to its id')
  await reject('reject-dir-compressed-chunk.pikg', 'aiws', 'dir', await zip(dirEntries.map((entry) => entry.name === chunks[0].name ? { ...entry, deflate: true } : entry)), 'a chunk entry must be stored, not deflated')
  const controlsEntries = await entriesOf(controls)
  const meta = parse(controlsEntries.find((entry) => entry.name === 'PACKAGE_META.json')!.bytes)
  const formatZip = structuredClone(meta)
  for (const entry of Object.values(formatZip.content_index) as Array<Record<string, unknown>>) entry.format = 'zip'
  await reject('reject-unknown-format.pikg', 'aiws', 'content-index', await zip(replace(controlsEntries, 'PACKAGE_META.json', json(formatZip))), 'content_index format is neither tar.gz nor dir')

  const webDir = await project('vwebdir', 'did:bns:alice', 'static-web', './site', async (dir) => {
    await Deno.mkdir(join(dir, 'site'), { recursive: true })
    await Deno.writeTextFile(join(dir, 'site', 'index.html'), '<h1>dir</h1>\n')
  })
  const webDirEntries = await entriesOf(await Deno.readFile(webDir))
  const site = (await pikg.readTarGz(webDirEntries.find((entry) => entry.name === 'web.tar.gz')!.bytes, 1 << 20))[0]
  const chunk = pikg.mixChunkId(site.bytes.length, pikg.sha256Hex(site.bytes))
  const closure = pikg.buildDirClosure('web', [{ path: site.path, size: site.bytes.length, chunks: [chunk] }])
  const webDoc2 = parse(webDirEntries.find((entry) => entry.name === 'APPDOC.json')!.bytes)
  const pkgMeta = parse(webDirEntries.find((entry) => entry.name === 'PACKAGE_META.json')!.bytes)
  const [oldId, oldValue] = Object.entries(pkgMeta.package_objects)[0] as [string, Record<string, unknown>]
  const newValue = { ...oldValue, size: closure.totalSize, content: closure.root }
  const newId = pikg.namedObjectId('pkg', newValue)
  webDoc2.pkg_list.web.pkg_objid = newId
  const newMeta = {
    '@schema': pkgMeta['@schema'],
    app_doc_id: pikg.appDocObjectId(webDoc2),
    package_objects: { [newId]: newValue },
    content_index: { [closure.root]: { sub_pkg_name: 'web', path: `objects/${closure.root}.json`, format: 'dir', size: closure.totalSize, digest: closure.root } },
  }
  void oldId
  await reject('reject-dir-on-web.pikg', 'web', 'content-index', await zip([
    { name: 'APPDOC.json', bytes: json(webDoc2) },
    { name: 'PACKAGE_META.json', bytes: json(newMeta) },
    ...[...closure.objects].map(([id, value]) => ({ name: `objects/${id}.json`, bytes: new TextEncoder().encode(pikg.canonicalObjectJson(value)) })),
    { name: `chunks/${chunk}`, bytes: site.bytes },
  ]), 'a dir sub package in a web App (only aiws accepts dir in this version)')

  await reject('reject-duplicate-entry.pikg', 'web', 'structure', await zip([...webEntries, webEntries.find((entry) => entry.name === 'web.tar.gz')!]), 'the same entry name twice')
  await reject('reject-path-traversal.pikg', 'web', 'structure', await zip([...webEntries, { name: '../evil.txt', bytes: new TextEncoder().encode('x') }]), 'an entry name leaving the package')
  await reject('reject-legacy-appdoc-wt.pikg', 'web', 'appdoc', await zip([...webEntries, { name: 'APPDOC.wt', bytes: new TextEncoder().encode('x') }]), 'the legacy APPDOC.wt entry')
  await reject('reject-no-appdoc.pikg', 'web', 'appdoc', await zip(without(webEntries, 'APPDOC.json')), 'neither APPDOC.json nor APPDOC.jwt')
  const payload = webEntries.find((entry) => entry.name === 'web.tar.gz')!.bytes.slice()
  payload[payload.length - 1] ^= 1
  await reject('reject-payload-digest.pikg', 'web', 'content', await zip(replace(webEntries, 'web.tar.gz', payload)), 'a tar.gz payload whose bytes do not match content_index')
  await reject('reject-object-id.pikg', 'web', 'object-graph', await zip([...webEntries, { name: `objects/${proofId}.json`, bytes: json({ ...proof, rank: 51 }) }]), 'an objects/ entry whose JSON does not hash to its name')
  // ---- model App (local-model-runtime-todo §4.3): no .pikg. A sample (feed item + cydir closure) and a .pikg both readers refuse ----
  const modelProject = join(work, 'vmodel')
  const modelWeights = join(work, 'vmodel-weights')
  await Deno.mkdir(modelProject, { recursive: true })
  await Deno.mkdir(modelWeights)
  const weightBytes = new TextEncoder().encode(`GGUF${'vector weights '.repeat(200)}`)
  await Deno.writeFile(join(modelWeights, 'vector-q4_k_m.gguf'), weightBytes)
  await cli(modelProject, ['--non-interactive', 'pikg', 'init', '.', '--name', 'vector-model-q4-k-m', '--owner', 'did:bns:buckyos', '--kind', 'model', '--source', 'http://127.0.0.1:3180/ndn/models'])
  const modelMetaPath = join(modelProject, 'dapp_meta', 'pikg.json')
  const modelMeta = JSON.parse(await Deno.readTextFile(modelMetaPath))
  modelMeta.sub_pkgs.model.model = {
    schema: 'buckyos.model/1',
    catalog: { driver: 'qwen', id: 'vector.model' },
    variant: 'q4_k_m',
    format: 'gguf',
    mode: 'chat',
    files: [{ role: 'model', name: 'vector-q4_k_m.gguf' }],
    mem_mb: { base: 100, per_1k_ctx: 4 },
    defaults: { ctx_size: 4096, parallel: 1 },
    license: { name: 'Apache-2.0', url: 'https://www.apache.org/licenses/LICENSE-2.0' },
    upstream: [{ name: 'vector-q4_k_m.gguf', url: 'https://example.org/vector/vector-q4_k_m.gguf', sha256: pikg.sha256Hex(weightBytes), size: weightBytes.length }],
    origin: 'shared PIKG vector',
  }
  await Deno.writeTextFile(modelMetaPath, JSON.stringify(modelMeta, null, 2))
  const modelBuilt = await cli(modelProject, ['pikg', 'build', '--content-dir', modelWeights])
  const modelDist = join(modelProject, 'dapp_dist')
  const modelItem = JSON.parse(await Deno.readTextFile(join(modelDist, 'vector-model-q4-k-m.model_app.json')))
  const modelClosure = JSON.parse(await Deno.readTextFile(join(modelDist, 'model.closure.json')))
  const modelSamples = [{
    feed_item: 'model-app.model_app.json',
    closure: 'model-app.closure.json',
    app_did: modelItem.app_did,
    app_doc_object_id: String(modelBuilt.app_doc_object_id),
    package_meta_id: String(modelBuilt.package_meta_id),
    content: String(modelBuilt.content),
    size: Number(modelBuilt.size),
    weights_dir: 'model-app-weights',
    note: 'model App: AppDoc + weight PackageMeta (config_feed local-models item) and the cydir closure of model-app-weights/ (one small weight file); the Rust side parses the item and rebuilds the closure from the folder',
  }]
  const weightChunk = pikg.mixChunkId(weightBytes.length, pikg.sha256Hex(weightBytes))
  const weightClosure = pikg.buildDirClosure('model', [{ path: 'vector-q4_k_m.gguf', size: weightBytes.length, chunks: [weightChunk] }])
  if (weightClosure.root !== modelBuilt.content) throw new Error(`model closure ${weightClosure.root} is not the built ${modelBuilt.content}`)
  await reject('reject-model-app.pikg', 'model', 'appdoc', await zip([
    { name: 'APPDOC.json', bytes: json(modelItem.app_doc) },
    {
      name: 'PACKAGE_META.json',
      bytes: json({
        '@schema': pkgMeta['@schema'],
        app_doc_id: pikg.appDocObjectId(modelItem.app_doc),
        package_objects: { [String(modelBuilt.package_meta_id)]: modelItem.package_meta },
        content_index: { [weightClosure.root]: { sub_pkg_name: 'model', path: `objects/${weightClosure.root}.json`, format: 'dir', size: weightClosure.totalSize, digest: weightClosure.root } },
      }),
    },
    ...[...weightClosure.objects].map(([id, value]) => ({ name: `objects/${id}.json`, bytes: new TextEncoder().encode(pikg.canonicalObjectJson(value)) })),
    { name: `chunks/${weightChunk}`, bytes: weightBytes },
  ]), 'a complete .pikg of a model App (dir sub package, objects, chunk): a model App never comes as a .pikg')

  for (const entry of Deno.readDirSync(HERE)) {
    if (entry.name.endsWith('.pikg')) Deno.removeSync(join(HERE, entry.name))
  }
  for (const vector of vectors) await Deno.copyFile(join(OUT, vector.file), join(HERE, vector.file))
  await Deno.writeTextFile(join(HERE, 'vectors.json'), `${JSON.stringify(vectors, null, 2)}\n`)
  await Deno.writeTextFile(join(HERE, 'model-app.model_app.json'), `${JSON.stringify(modelItem, null, 2)}\n`)
  await Deno.writeTextFile(join(HERE, 'model-app.closure.json'), `${JSON.stringify(modelClosure, null, 2)}\n`)
  await Deno.mkdir(join(HERE, 'model-app-weights'), { recursive: true })
  await Deno.writeFile(join(HERE, 'model-app-weights', 'vector-q4_k_m.gguf'), weightBytes)
  await Deno.writeTextFile(join(HERE, 'model_apps.json'), `${JSON.stringify(modelSamples, null, 2)}\n`)
  console.log(`${vectors.length} vectors`)
} finally {
  await Deno.remove(work, { recursive: true })
}
