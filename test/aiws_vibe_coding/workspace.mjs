import { archive, load, options, runId, Zone } from './env.mjs'

const { config: path, write, run: given } = options()
const config = load(path)
const run = runId(given)
if (!write) {
  console.log('Would create one empty commands workspace and one Vibe Coding workspace for ' + run + '.')
  process.exit(0)
}
const owner = await new Zone(config).login()
const out = archive(config, run)
const file = 'workspaces.json'
const workspaces = out.has(file) ? out.read(file) : {}
for (const [name, method, params] of [
  ['devices', 'ws.create', { title: '受控命令 ' + run }],
  ['flow', 'ext.create_from_template', { pkg_id: 'vibe-coding.buckyos.bns.did', template_id: 'vibe-coding', title: 'vibe coding ' + run }],
]) {
  if (workspaces[name]) continue
  const { workspace_id } = await owner.call('aiworkspace', method, params)
  if (!/^ws_[a-z0-9_-]+$/i.test(workspace_id)) throw Error(method + ' failed')
  workspaces[name] = workspace_id
  out.write(file, workspaces)
}
console.log(JSON.stringify({ workspaces }, null, 2))
