import { existsSync, writeFileSync } from 'node:fs'
import { isDeepStrictEqual } from 'node:util'
import { binding, checkCatalog, checkRuntime, ops, ownerAgent, scopes } from './plan.mjs'
import { load, options, Zone } from './env.mjs'

const { config: path, write, rest } = options()
const [role, name, root, file] = rest
if (!file || rest.length !== 4 || rest.some((item) => !item.trim() || item.startsWith('--'))) throw Error('enroll.mjs --config FILE ROLE NAME WORK_FOLDER URL_FILE [--write]')
const config = load(path)
const { profile_id, isolated } = binding(config, role)
const workspaces = scopes(config)
if (existsSync(file)) throw Error('Choose a new URL file before creating a device')
const env = {
  AIWS_WORKSPACES: workspaces.join(','),
  AIWS_REPOS: config.github.allow.map((repo) => repo.toLowerCase()).join(','),
  AIWS_ISOLATED: isolated ? '1' : '0',
  ...(config.devices[role].path ? { PATH: config.devices[role].path } : {}),
}
const owner = await new Zone(config).login()
const data = await owner.call('aiworkspace', 'macro.commands', { workspace_id: config.workspaces.flow })
checkCatalog(data, true)
const agent = await ownerAgent(owner, config, data.agents)
if (!write) {
  console.log('· would add the device ' + name + ' (' + root + ') to ' + config.zone.host + ' and switch it on for ' + agent.agent_id + '. Run again with --write to do this.')
  process.exit(0)
}
const { device, access_url } = await owner.call('control-panel', 'executor.device.create', {
  name, profiles: { [profile_id]: { workdir_roots: [root], ops, env } },
})
writeFileSync(file, access_url + '\n', { mode: 0o600, flag: 'wx' })
const runtime = 'exec-' + device.executor_id
await owner.call('control-panel', 'agent.update', { agent_id: agent.agent_id, runtimes: { [runtime]: { enabled: true } } })
const saved = await owner.call('control-panel', 'agent.get', { agent_id: agent.agent_id })
checkRuntime(saved, runtime, { profile_id, executor_id: device.executor_id })
if (agent.settings.configured_default_runtime_id !== saved.settings.configured_default_runtime_id ||
    Object.entries(agent.settings.runtimes).some(([key, prior]) => !isDeepStrictEqual(saved.settings.runtimes[key], prior))) throw Error('Unexpected Agent runtime changes during enrollment. Check the Agent before continuing.')
console.log(runtime + '  ' + name + '\nThe access URL is in ' + file + ': start the Agent daemon of the device with it, then delete the file.')
