// 连连看：SYS-25 的样本，一个带脚本后端的应用。
// 后端出牌（打乱的牌面）、记住玩家名字和通关成绩，数据写在 BUCKYOS_DATA_DIR；前端是同目录的 index.html。
// 本地试跑：BUCKYOS_SERVICE_PORT=38517 deno run --allow-net --allow-env --allow-read --allow-write main.ts

const VERSION = '0.1.0'
const ROWS = 6
const COLS = 8
const FACES = ['🍎', '🍋', '🍇', '🍑', '🥝', '🍒', '🍐', '🥥', '🍓', '🍌', '🍊', '🍉']

const here = new URL('.', import.meta.url)
const dataDir = Deno.env.get('BUCKYOS_DATA_DIR') ?? Deno.env.get('SCRIPT_DATA_ROOT') ?? './data'
const dataFile = `${dataDir}/lianliankan.json`

interface Score {
  player: string
  seconds: number
  at: string
}
interface State {
  player: string
  scores: Score[]
  boards: number
}

async function load(): Promise<State> {
  try {
    return { player: '', scores: [], boards: 0, ...JSON.parse(await Deno.readTextFile(dataFile)) }
  } catch {
    return { player: '', scores: [], boards: 0 }
  }
}

async function save(state: State) {
  await Deno.mkdir(dataDir, { recursive: true })
  const tmp = `${dataFile}.tmp`
  await Deno.writeTextFile(tmp, JSON.stringify(state, null, 2))
  await Deno.rename(tmp, dataFile)
}

function board(): string[] {
  const tiles: string[] = []
  for (let i = 0; i < (ROWS * COLS) / 2; i += 1) tiles.push(FACES[i % FACES.length], FACES[i % FACES.length])
  for (let i = tiles.length - 1; i > 0; i -= 1) {
    const j = Math.floor(Math.random() * (i + 1))
    ;[tiles[i], tiles[j]] = [tiles[j], tiles[i]]
  }
  return tiles
}

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json; charset=utf-8', 'cache-control': 'no-store' } })

async function handle(req: Request): Promise<Response> {
  const url = new URL(req.url)
  if (url.pathname === '/' || url.pathname === '/index.html') {
    return new Response(await Deno.readFile(new URL('index.html', here)), { headers: { 'content-type': 'text/html; charset=utf-8' } })
  }
  if (url.pathname === '/api/board' && req.method === 'GET') {
    const state = await load()
    state.boards += 1
    await save(state)
    return json({ version: VERSION, rows: ROWS, cols: COLS, tiles: board(), boards: state.boards })
  }
  if (url.pathname === '/api/state' && req.method === 'GET') {
    const state = await load()
    return json({ version: VERSION, player: state.player, scores: state.scores, boards: state.boards })
  }
  if (url.pathname === '/api/player' && req.method === 'PUT') {
    const { name } = await req.json().catch(() => ({ name: '' }))
    const player = String(name ?? '').trim().slice(0, 40)
    if (!player) return json({ error: '名字不能为空' }, 400)
    const state = await load()
    state.player = player
    await save(state)
    return json({ player })
  }
  if (url.pathname === '/api/score' && req.method === 'POST') {
    const { seconds } = await req.json().catch(() => ({ seconds: 0 }))
    const value = Number(seconds)
    if (!Number.isFinite(value) || value <= 0) return json({ error: '成绩不对' }, 400)
    const state = await load()
    state.scores = [...state.scores, { player: state.player || '无名', seconds: Math.round(value), at: new Date().toISOString() }]
      .sort((a, b) => a.seconds - b.seconds)
      .slice(0, 10)
    await save(state)
    return json({ scores: state.scores })
  }
  return json({ error: 'not found' }, 404)
}

const port = Number(Deno.env.get('BUCKYOS_SERVICE_PORT') ?? '3000')
Deno.serve({ hostname: '0.0.0.0', port }, (req) => handle(req).catch((error) => json({ error: String(error) }, 500)))
