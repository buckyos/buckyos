import { createHash } from 'node:crypto'
import { mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs'
import https from 'node:https'
import { join, relative, resolve, sep } from 'node:path'
import { build, defineConfig, runnerImport, searchForWorkspaceRoot, type Plugin, type Rolldown } from 'vite'
import react from '@vitejs/plugin-react'

function jumpAssets(): Plugin {
  return {
    name: 'zone-jump',
    generateBundle() {
      for (const name of ['index.html', 'jump-page.js', 'jump-core.js', 'invoke.js', 'qr.js', 'jump.css', 'favicon.svg', 'favicon.ico', 'apple-touch-icon.png']) {
        this.emitFile({ type: 'asset', fileName: 'jump/' + name, source: readFileSync(resolve(import.meta.dirname, '../jump', name)) })
      }
    },
  }
}

// Desktop service worker (application resources for a cold start without the network): after the
// bundle is written, list every built file and generate `sw.js` next to index.html from
// src/service-worker/sw.template.js. The version is a hash of all file contents, so any change of
// the build is a new cache. See src/serviceWorker.ts for the registration.
function desktopServiceWorker(): Plugin {
  let outDir = 'dist'
  return {
    name: 'desktop-service-worker',
    apply: 'build',
    configResolved(config) { outDir = resolve(config.root, config.build.outDir) },
    closeBundle() {
      const files: string[] = []
      const walk = (dir: string) => {
        for (const name of readdirSync(dir)) {
          const path = join(dir, name)
          if (statSync(path).isDirectory()) walk(path)
          else files.push(relative(outDir, path).split(sep).join('/'))
        }
      }
      try { walk(outDir) } catch { return } // the build failed before writing anything
      const precache = files.filter((file) => file !== 'sw.js' && !file.endsWith('.map') && !file.startsWith(PDFJS_PREFIX) && !file.startsWith(PRINT_PREFIX) && !file.startsWith('open-source/') && !file.startsWith('jump/') && !file.startsWith('system-apps')).sort()
      if (!precache.includes('index.html')) return
      const hash = createHash('sha256')
      for (const file of precache) hash.update(file).update('\0').update(readFileSync(join(outDir, file)))
      const template = readFileSync(resolve(import.meta.dirname, 'src/service-worker/sw.template.js'), 'utf8')
      writeFileSync(join(outDir, 'sw.js'), template.replace('__SW_VERSION__', hash.digest('hex').slice(0, 16)).replace('__SW_PRECACHE__', JSON.stringify(precache)))
    },
  }
}

// The list of the desktop's system apps and their icons, for the BuckyOS client: `system-apps.json` and `system-apps/`,
// made from the desktop's own catalog (src/app/standalone/manifest.ts) at build time, and on request by the dev server.
function systemApps(): Plugin {
  const read = (path: string) => readFileSync(resolve(import.meta.dirname, path), 'utf8')
  const make = async (): Promise<Record<string, string>> => {
    const { module } = await runnerImport<{ systemAppsFiles: (input: unknown) => Record<string, string> }>(
      resolve(import.meta.dirname, 'src/app/standalone/manifest.ts'),
      { configFile: false, root: import.meta.dirname, logLevel: 'warn' },
    )
    const tokens = Object.fromEntries([...read('node_modules/@buckyos/desktop-shared/dist/tokens.css').matchAll(/(--cp-app-[\w-]+):\s*([^;]+);/g)].map((m) => [m[1], m[2]]))
    const locales = resolve(import.meta.dirname, 'src/i18n/locales')
    const languagePacks = Object.fromEntries(readdirSync(locales).filter((name) => name.endsWith('.json')).map((name) => [name.slice(0, -5), JSON.parse(readFileSync(join(locales, name), 'utf8'))]))
    return module.systemAppsFiles({
      tokens, languagePacks,
      images: { aiworkspace: read('public/aiworkspace/icon.svg'), 'my-sn-account': read('public/my-sn-account/icon.svg') },
    })
  }
  return {
    name: 'desktop-system-apps',
    configureServer(server) {
      let files: Promise<Record<string, string>> | undefined
      server.watcher.on('change', () => { files = undefined })
      server.middlewares.use((req, res, next) => {
        const path = (req.url ?? '').split('?')[0]
        if (path !== '/system-apps.json' && !path.startsWith('/system-apps/')) return next()
        files ??= make()
        files.then((all) => {
          const content = all[path.slice(1)]
          if (content === undefined) { res.statusCode = 404; res.end(); return }
          res.setHeader('Content-Type', path.endsWith('.svg') ? 'image/svg+xml' : 'application/json')
          res.end(content)
        }, next)
      })
    },
    async generateBundle() {
      for (const [fileName, source] of Object.entries(await make())) this.emitFile({ type: 'asset', fileName, source })
    },
  }
}

// pdf.js's CMaps (CJK text of older PDFs) and standard font data (PDFs that do not embed the 14 base fonts), served
// next to the app under aiworkspace/pdfjs/ and fetched only by pages that need them (PDF 导入方案 §2): never precached.
const PDFJS_ASSET_DIRS = ['cmaps', 'standard_fonts', 'wasm', 'iccs']
const PDFJS_PREFIX = 'aiworkspace/pdfjs/'
const PDFJS_DECODERS = new Set(['jbig2.wasm', 'jbig2_nowasm_fallback.js', 'openjpeg.wasm', 'openjpeg_nowasm_fallback.js', 'qcms_bg.wasm'])
function pdfjsAsset(dir: string, name: string) {
  if (name.startsWith('LICENSE')) return true
  if (dir === 'wasm') return PDFJS_DECODERS.has(name)
  if (dir === 'iccs') return name === 'CGATS001Compat-v2-micro.icc'
  return /\.(bcmap|pfb|ttf)$/.test(name)
}
function pdfjsAssets(): Plugin {
  const root = resolve(import.meta.dirname, 'node_modules/pdfjs-dist')
  const types: Record<string, string> = { '.bcmap': 'application/octet-stream', '.pfb': 'application/octet-stream', '.ttf': 'font/ttf', '.icc': 'application/vnd.iccprofile', '.wasm': 'application/wasm', '.js': 'text/javascript' }
  return {
    name: 'aiworkspace-pdfjs-assets',
    configureServer(server) {
      server.middlewares.use((req, res, next) => {
        const path = (req.url ?? '').split('?')[0]
        const m = new RegExp(`^/${PDFJS_PREFIX}(${PDFJS_ASSET_DIRS.join('|')})/([\\w.-]+)$`).exec(path)
        if (!m) return next()
        if (!pdfjsAsset(m[1], m[2])) { res.statusCode = 404; res.end(); return }
        try {
          const body = readFileSync(join(root, m[1], m[2]))
          res.setHeader('Content-Type', m[2].startsWith('LICENSE') ? 'text/plain' : types[m[2].slice(m[2].lastIndexOf('.'))] ?? 'application/octet-stream')
          res.end(body)
        } catch { res.statusCode = 404; res.end() }
      })
    },
    generateBundle() {
      for (const dir of PDFJS_ASSET_DIRS) {
        for (const name of readdirSync(join(root, dir))) {
          // the data files and their licences (Adobe's CMaps, Foxit's and Liberation fonts)
          if (!pdfjsAsset(dir, name)) continue
          this.emitFile({ type: 'asset', fileName: `${PDFJS_PREFIX}${dir}/${name}`, source: readFileSync(join(root, dir, name)) })
        }
      }
    },
  }
}

// The AI Workspace page of a Workspace's own origin (`aiws-<id>.<zone>`, 内核架构改进 T4-8): the second entry of this
// build, `aiws.html`, which the aiworkspace service serves there. The dev and preview servers do the same for a
// request whose Host is such an origin (`aiws-<label>.localhost` resolves to loopback in browsers): a navigation
// gets aiws.html, files and /kapi are untouched.
const WORKSPACE_HOST = /^aiws-[a-z0-9]+\./
function aiwsHostPages(): Plugin {
  const rewrite = (req: { headers: { host?: string; accept?: string }; method?: string; url?: string }, _res: unknown, next: () => void) => {
    const path = (req.url ?? '').split('?')[0]
    if (req.method === 'GET' && WORKSPACE_HOST.test(req.headers.host ?? '') && /text\/html/.test(req.headers.accept ?? '') && !path.startsWith('/kapi/') && !/\.[a-z0-9]+$/i.test(path)) {
      req.url = '/aiws.html'
    }
    next()
  }
  return {
    name: 'aiworkspace-host-pages',
    configureServer(server) { server.middlewares.use(rewrite) },
    configurePreviewServer(server) { server.middlewares.use(rewrite) },
  }
}

const DRAWIO_DIR = resolve(import.meta.dirname, '../aiworkspace/import-drawio')
// The PDF importer shared with Deno and Agents (PDF 导入方案 §4): pdf.js page data → the draw.io importer's plans.
const PDF_DIR = resolve(import.meta.dirname, '../aiworkspace/import-pdf')
// The table importer shared with the Deno CLI (表格数据导入 TODO §2.1): pasted tables, CSV, xlsx, SQLite → TableSource plans.
const TABLE_DIR = resolve(import.meta.dirname, '../aiworkspace/import-table')
const OFFICE_DIR = resolve(import.meta.dirname, '../aiworkspace/import-office')
// The Block-controls shared with Deno and Agents (脑图 TODO M1): layout, measuring, outline conversion, catalogue.
const CONTROLS_DIR = resolve(import.meta.dirname, '../aiworkspace/controls')
// The page model and flow pagination of printing (打印 TODO T1, T2), shared with the print renderer and Deno tests.
const PRINT_DIR = resolve(import.meta.dirname, '../aiworkspace/print')
const VIDEO_DIR = resolve(import.meta.dirname, '../aiworkspace/video-edit')
// The local executor's program runner (src/app/aiworkspace/executor/program.worker.ts with the program host
// src/frame/aiworkspace/aiws/aiws.js, the file the service runs) as one classic script text,
// `import runner from 'virtual:aiws-program-runner'`: programHost.ts starts it from a blob inside a sandboxed iframe,
// where Chromium does not start a module Worker. Built by a nested build, in dev and production alike.
const PROGRAM_RUNNER_ID = 'virtual:aiws-program-runner'
function aiwsProgramRunner(): Plugin {
  const entry = resolve(import.meta.dirname, 'src/app/aiworkspace/executor/program.worker.ts')
  return {
    name: 'aiworkspace-program-runner',
    resolveId(id) { return id === PROGRAM_RUNNER_ID ? `\0${PROGRAM_RUNNER_ID}` : null },
    async load(id) {
      if (id !== `\0${PROGRAM_RUNNER_ID}`) return null
      const out = await build({
        configFile: false,
        root: import.meta.dirname,
        publicDir: false,
        logLevel: 'warn',
        build: { write: false, minify: false, emptyOutDir: false, lib: { entry, formats: ['iife'], name: 'aiwsProgramRunner' } },
      }) as Rolldown.RolldownOutput | Rolldown.RolldownOutput[]
      const chunk = (Array.isArray(out) ? out[0] : out).output[0]
      for (const file of chunk.moduleIds) this.addWatchFile(file)
      return `export default ${JSON.stringify(chunk.code)}`
    },
  }
}

// The print renderer (打印 TODO T7, Q20): `dist/aiws-print/` — index.html, print.css and print.js — which the aiworkspace
// service copies into every print package next to the package's data.js. `media.page` opens a package over file://,
// where Chromium runs no module script and fetches no local file: print.js is one classic script (IIFE) with every
// dynamic import and every WASM (the aiworkspace core, loro) inlined as data: URLs. Built after the Desktop bundle by a
// nested build with the same aliases; not precached by the Desktop's service worker.
const PRINT_PREFIX = 'aiws-print/'
const PRINT_ENTRY = resolve(import.meta.dirname, 'src/app/aiworkspace/print/renderer/main.tsx')
const PRINT_HTML = `<!doctype html>
<html>
<head>
<meta charset="utf-8">
<title>AI Workspace print</title>
<link rel="stylesheet" href="print.css">
</head>
<body>
<div id="aiws-print"></div>
<script src="data.js"></script>
<script src="print.js"></script>
</body>
</html>
`
function aiwsPrintRenderer(): Plugin {
  let outDir = 'dist'
  // the fallback `new URL('<name>.wasm', import.meta.url)` of wasm-bindgen and sqlite-wasm would inline each module a
  // second time: the renderer always hands over the inlined module (init(), `locateFile`). sqlite-wasm's OPFS proxy
  // script is only started inside a Worker. Left in, each is one source line of up to a megabyte of base64, which some
  // rolldown versions print whole with their EMPTY_IMPORT_META warning.
  const noWasmFallback: Plugin = {
    name: 'aiws-print-no-wasm-fallback',
    enforce: 'pre',
    transform(code, id) {
      if (/_wasm\.js$/.test(id)) return code.replace(/new URL\((['"])[\w.-]+_bg\.wasm\1,\s*import\.meta\.url\)/g, 'undefined')
      if (/\/sqlite-wasm\/dist\/index\.mjs$/.test(id)) {
        return code
          .replace(/new URL\((['"])sqlite3\.wasm\1,\s*import\.meta\.url\)\.href/g, 'undefined')
          .replace(/new URL\((['"])sqlite3-opfs-async-proxy\.js\1,\s*import\.meta\.url\)/g, "new URL('data:,')")
      }
      return null
    },
  }
  // a print loads nothing from the network (the Desktop's web fonts included) and starts no Worker: no wish program,
  // no replica, no importer, no pdf.js — their scripts stay out of the package
  const offline: Plugin = {
    name: 'aiws-print-offline',
    enforce: 'pre',
    resolveId(id) { return id === PROGRAM_RUNNER_ID || /pdf\.worker[\w.]*\.mjs\?url$/.test(id) ? `\0aiws-print-empty:${id}` : null },
    load(id) { return id.startsWith('\0aiws-print-empty:') ? 'export default ""' : null },
    transform(code, id) {
      if (id.endsWith('.css')) return code.replace(/@import\s+url\(['"]?https?:[^)]*\)\s*;?/g, '')
      if (/\.(ts|tsx|js|mjs)$/.test(id) && code.includes('new Worker(new URL(')) return code.replace(/new Worker\(new URL\((['"])[^'"]+\1,\s*import\.meta\.url\)/g, "new Worker('data:,'")
      return null
    },
  }
  return {
    name: 'aiworkspace-print-renderer',
    apply: 'build',
    configResolved(config) { outDir = resolve(config.root, config.build.outDir) },
    async writeBundle() {
      const dir = join(outDir, 'aiws-print')
      await build({
        configFile: false,
        root: import.meta.dirname,
        publicDir: false,
        logLevel: 'warn',
        plugins: [offline, noWasmFallback, react()],
        resolve: { alias: ALIASES },
        define: { 'process.env.NODE_ENV': JSON.stringify('production') },
        build: {
          outDir: dir, emptyOutDir: true, copyPublicDir: false, assetsInlineLimit: () => true, cssCodeSplit: false, reportCompressedSize: false,
          lib: { entry: PRINT_ENTRY, formats: ['iife'], name: 'aiwsPrint', fileName: () => 'print.js', cssFileName: 'print' },
        },
      })
      mkdirSync(dir, { recursive: true })
      writeFileSync(join(dir, 'index.html'), PRINT_HTML)
    },
  }
}

// The loro `web` build and the code shared with Deno (see `resolve.alias` below), for the Desktop and the print renderer.
const ALIASES = [
  { find: /^loro-crdt$/, replacement: 'loro-crdt/web' },
  { find: /^@drawio\//, replacement: `${DRAWIO_DIR}/` },
  { find: /^@pdf\//, replacement: `${PDF_DIR}/` },
  { find: /^@table\//, replacement: `${TABLE_DIR}/` },
  { find: /^@office\//, replacement: `${OFFICE_DIR}/` },
  { find: /^@controls\//, replacement: `${CONTROLS_DIR}/` },
  { find: /^@print\//, replacement: `${PRINT_DIR}/` },
  { find: /^@video\//, replacement: `${VIDEO_DIR}/` },
]

// NFSP dev proxy: nfs-server has no CORS (in production the zone gateway
// forwards the same-origin root path /nfs/v1/* to it), so dev mirrors that
// shape by proxying. Point VITE_NFS_PROXY at a running nfs_server (e.g.
// http://127.0.0.1:3260 standalone, or http://127.0.0.1:4110 buckyos mode)
// and open the app with ?fbData=nfsp to run the File Browser on the real
// backend from `pnpm run dev`.
// Zone dev proxy: point VITE_ZONE_PROXY at the zone root origin (e.g.
// https://test.buckyos.io for the DV zone) and start the desktop with
// VITE_CP_USE_MOCK=false. Every kRPC / SSO / NDM call then stays same-origin
// on the dev server and is forwarded to the gateway with the zone's Host and
// TLS server name (the control panel only issues system session tokens to the
// zone root origin); cookies are re-scoped to the dev origin so the SSO
// refresh flow keeps working. VITE_ZONE_PROXY_IP pins the gateway address
// when the zone host does not resolve to it locally (DV zones use /etc/hosts).
// AI Workspace dev proxy: the aiworkspace service sends no CORS headers (in
// production the zone gateway serves /kapi/aiworkspace same-origin). Point
// AIWS_BACKEND at a standalone backend (e.g. http://127.0.0.1:4120) to forward
// /kapi/aiworkspace to it; unset, nothing changes. See src/app/aiworkspace/README.md.
// HomeStation dev proxy: HS_BACKEND (e.g. http://127.0.0.1:4131, the `devnet` example's `me`
// node) forwards /kapi/homestation and the zone-level protocol paths /home/* to it. See
// src/app/homestation/UI_DATAMODEL.md §11.
export default defineConfig(() => {
  const nfsTarget = process.env.VITE_NFS_PROXY
  const zoneTarget = process.env.VITE_ZONE_PROXY
  const zoneIp = process.env.VITE_ZONE_PROXY_IP
  const aiwsTarget = process.env.AIWS_BACKEND
  const hsTarget = process.env.HS_BACKEND
  const hsProxy = hsTarget
    ? Object.fromEntries(['/kapi/homestation', '^/home/'].map((path) => [path, { target: hsTarget, changeOrigin: true }]))
    : {}
  const zoneAgent = zoneTarget
    ? new https.Agent({
        rejectUnauthorized: false,
        keepAlive: false,
        lookup: zoneIp
          ? ((_host, options, callback) => {
              const family = zoneIp.includes(':') ? 6 : 4
              if (typeof options === 'object' && options.all) callback(null, [{ address: zoneIp, family }])
              else callback(null, zoneIp, family)
            }) as https.AgentOptions['lookup']
          : undefined,
      })
    : undefined
  const zoneProxy = zoneTarget
    ? Object.fromEntries(['/kapi', '/sso_callback', '/sso_refresh', '/sso_logout', '/ndm', '/api', '/1.0/identifiers'].map((path) => [path, {
        target: zoneTarget,
        changeOrigin: true,
        secure: false,
        agent: zoneAgent,
        cookieDomainRewrite: { '*': '' },
        // the Agent browser's screen: /kapi/<agent_id>/browser/screen
        ...(path === '/kapi' ? { ws: true } : {}),
      }]))
    : {}
  return {
    base: '/',
    plugins: [react(), jumpAssets(), systemApps(), pdfjsAssets(), aiwsHostPages(), aiwsProgramRunner(), aiwsPrintRenderer(), desktopServiceWorker()],
    // two pages of one build: the Desktop (index.html) and a Workspace's own page (aiws.html), sharing their chunks
    build: { rollupOptions: { input: { index: resolve(import.meta.dirname, 'index.html'), aiws: resolve(import.meta.dirname, 'aiws.html') } } },
    // The Replica Worker (src/app/aiworkspace/offline/replica.worker.ts) is a module worker.
    worker: { format: 'es' as const },
    // sqlite-wasm locates its .wasm relative to its own module; pre-bundling would move the module.
    optimizeDeps: { exclude: ['@sqlite.org/sqlite-wasm'] },
    resolve: {
      // loro-crdt's default browser entry imports its .wasm as an ES module, which Vite does not
      // support without an extra plugin. The `web` build is the same code with an explicit init()
      // (called in src/app/aiworkspace/richtext/loro.ts); loro-prosemirror must see the same instance.
      // The draw.io importer and the canvas geometry it shares live outside the app (they also run in Deno):
      // src/frame/aiworkspace/import-drawio (draw.io 导入 TODO §3).
      alias: ALIASES,
      // @buckyos/desktop-shared takes the WebSDK as a peer: one instance, whatever node_modules is linked from.
      dedupe: ['buckyos'],
    },
    server: {
      fs: { allow: [searchForWorkspaceRoot(process.cwd()), resolve(import.meta.dirname, '../jump'), resolve(import.meta.dirname, '../../apps/shared'), resolve(import.meta.dirname, '../../tools/buckyos-agent/site-sources'), DRAWIO_DIR, PDF_DIR, TABLE_DIR, OFFICE_DIR, CONTROLS_DIR, PRINT_DIR, VIDEO_DIR] },
      host: '0.0.0.0',
      port: 5174,
      proxy: {
        // listed first: more specific than the zone proxy's /kapi
        ...(aiwsTarget ? { '/kapi/aiworkspace': { target: aiwsTarget, changeOrigin: true, ws: true } } : {}),
        ...hsProxy,
        ...(nfsTarget ? { '/nfs/v1': { target: nfsTarget, changeOrigin: true }, '/ndm': { target: nfsTarget, changeOrigin: true }, '/bucket/v1': { target: nfsTarget, changeOrigin: true } } : {}),
        ...zoneProxy,
      },
    },
    // `vite preview` serves the production build (with its service worker); the AI Workspace e2e
    // suite uses it with the same backend forward as the dev server.
    preview: {
      proxy: {
        ...(aiwsTarget ? { '/kapi/aiworkspace': { target: aiwsTarget, changeOrigin: true, ws: true } } : {}),
        ...(nfsTarget ? { '/nfs/v1': { target: nfsTarget, changeOrigin: true }, '/ndm': { target: nfsTarget, changeOrigin: true }, '/bucket/v1': { target: nfsTarget, changeOrigin: true } } : {}),
        ...hsProxy,
      },
    },
  }
})
