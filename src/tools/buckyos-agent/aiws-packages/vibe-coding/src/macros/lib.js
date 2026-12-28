async function must(runtime, action, params, what) {
  const r = await runtime.exec(action, params)
  if (r.exit_code !== 0) throw Error(what + '失败。' + why(r))
  return r.stdout.trim()
}

const ok = async (runtime, action, params) => (await runtime.exec(action, params)).exit_code === 0

const refused = (r) => r.exit_code !== 0 && /HTTP 4\d\d|GraphQL:|gh auth login/i.test(r.stderr)

async function settle(read, waits = 5) {
  for (let n = 0; ; n++) {
    const found = await read()
    if (found || n === waits) return found
    await new Promise((done) => setTimeout(done, 1000 * 2 ** n))
  }
}

function why(r) {
  const text = r.stderr + '\n' + r.stdout
  if (r.exit_code === 127 || /command not found|not recognized as/i.test(text)) return '设备上没有这个程序。'
  if (/gh auth login|not logged in|authentication failed|bad credentials|HTTP 401|could not read Username/i.test(text)) return 'OOD1 上的 gh 未登录或登录已失效，请管理员在 OOD1 处理。'
  if (/rate limit|HTTP 429/i.test(text)) return 'GitHub 限流，请稍后再试。'
  if (/could not resolve host|connection (refused|reset|timed out)|no such host|network is unreachable|TLS handshake|i\/o timeout|error connecting/i.test(text)) return '网络连不上 GitHub。'
  if (/could not resolve to a repository|repository not found|HTTP 404/i.test(text)) return '仓库、分支或条目不可见，请核对地址和 OOD1 账号的权限。'
  if (/HTTP 403|resource not accessible|must have|permission|protected branch/i.test(text)) return '权限不足。' + clip(r.stderr || r.stdout, 300)
  return '退出码 ' + r.exit_code + '。' + clip(r.stderr || r.stdout, 400)
}

function jsonLines(text) {
  const rows = []
  for (const row of text.split('\n')) {
    if (!row.trim()) continue
    try {
      rows.push(JSON.parse(row))
    } catch {
      break
    }
  }
  return rows
}

async function carry(aiws, from, to, alias, { slug, ref, branch, sha }) {
  await must(to, 'init', { slug }, '准备设备上的仓库')
  if (await ok(to, 'has', { slug, sha })) return
  const seen = await to.exec('seen', { slug })
  const have = seen.exit_code === 0 ? seen.stdout.trim() : ''
  const since = have && (await ok(from, 'has', { slug, sha: have }))
  await must(from, since ? 'bundle_since' : 'bundle', since ? { slug, ref, have } : { slug, ref }, '打包 ' + ref)
  await aiws.copy('github:out', alias + ':in')
  await must(to, 'take', { slug, ref, branch }, '在设备上接收 ' + branch)
  if (!(await ok(to, 'has', { slug, sha }))) throw Error('设备收到的提交与核准的 ' + sha.slice(0, 12) + ' 不一致。')
  await must(to, 'mark', { slug, sha }, '记录设备上的版本')
}

async function consult(dev, tool, prompt, params = {}) {
  await dev.write('prompt', prompt)
  const r = await dev.exec(tool, params)
  let text = r.stdout
  if (tool === 'codex' && r.exit_code === 0) text = await dev.read('answer').catch(() => r.stdout)
  if (tool === 'claude') {
    const outer = answerOf(r.stdout)
    if (typeof outer?.result === 'string') text = outer.result
    if (outer?.is_error) return { ok: false, text, answer: null, problem: clip(text, 1500) || '执行器报告失败。' }
  }
  if (r.exit_code !== 0) return { ok: false, text, answer: null, problem: '退出码 ' + r.exit_code + '。' + clip(r.stderr || text, 1500) }
  return { ok: true, text, answer: answerOf(text), problem: '' }
}

const TOOL = { codex: 'Codex', claude: 'Claude Code' }

function record(aiws, { subject, result, report, need = '', device = '', tool = '', prompt = '' }) {
  aiws.result.rows(
    'log',
    'log',
    [
      {
        运行: aiws.request.run_id,
        操作: TITLE,
        对象: line(subject),
        结果: line(result),
        报告: clip(report, 20000),
        设备: device,
        执行器: TOOL[tool] ?? '',
        提示词: clip(prompt, 20000),
        提示词版本: prompt ? stamp(prompt) : '',
        宏版本: String(aiws.request.release?.version ?? ''),
        关联: need,
        时间: aiws.request.now ?? new Date().toISOString(),
      },
    ],
    { key: ['运行'] },
  )
}

function docOf(aiws, item) {
  const doc = aiws.input('docs').members().find((member) => member.entity_id === item.文档)
  if (!doc) throw Error('找不到「' + item.标题 + '」的需求文档。')
  return doc.markdown()
}

function theItem(aiws, id, kind) {
  const item = aiws.input('items').rows().find((row) => row._id === id)
  if (!item) throw Error('找不到这张卡片，请刷新后重试。')
  if (item.样例 === true) throw Error('这是样例。请先添加自己的仓库和需求，再运行。')
  if (kind && item.类型 !== kind) throw Error('这张卡片不是' + kind + '。')
  if (item.关闭 === true) throw Error('这张卡片已关闭。')
  return item
}

const bullets = (list) => list.map((item) => '- ' + item).join('\n')
