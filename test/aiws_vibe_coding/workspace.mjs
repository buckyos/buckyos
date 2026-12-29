import { checkCatalog, workbenchPackage } from './plan.mjs'
import { archive, load, options, runId, Zone } from './env.mjs'

const { config: path, write, run: given, rest } = options()
if (rest.length) throw Error('workspace.mjs --config FILE --run RUN [--write]')
const config = load(path)
const run = runId(given)
if (!write) {
  console.log('Would create one empty commands workspace and one Vibe Coding workspace for ' + run + '.')
  process.exit(0)
}
const owner = await new Zone(config).login()
const { pkg_id } = await workbenchPackage(owner)
const out = archive(config, run)
const file = 'workspaces.json'
const workspaces = out.has(file) ? out.read(file) : {}
for (const [name, method, params] of [
  ['devices', 'ws.create', { title: '受控命令 ' + run }],
  ['flow', 'ext.create_from_template', { pkg_id, template_id: 'vibe-coding', title: 'vibe coding ' + run }],
]) {
  if (!workspaces[name]) {
    const { workspace_id } = await owner.call('aiworkspace', method, params)
    if (!/^ws_[a-z0-9_-]+$/i.test(workspace_id)) throw Error(method + ' failed')
    workspaces[name] = workspace_id
    out.write(file, workspaces)
  }
  checkCatalog(await owner.call('aiworkspace', 'macro.commands', { workspace_id: workspaces[name] }), name === 'flow')
}
console.log(JSON.stringify({ workspaces }, null, 2))
