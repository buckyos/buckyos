import { writeFileSync } from 'node:fs'
import { load, options, Zone } from './env.mjs'

const { config: path, write, rest } = options()
const [name, root, file] = rest
if (!file) throw Error('enroll.mjs --config FILE NAME WORK_FOLDER URL_FILE [--write]')
const config = load(path)
const owner = await new Zone(config).login()
const { agents } = await owner.call('control-panel', 'agent.list', {})
const agent = agents.find((one) => (config.zone.agent ? one.agent_id === config.zone.agent || one.name === config.zone.agent : agents.length === 1))
if (!agent) throw Error('set zone.agent to one of: ' + agents.map((one) => one.agent_id).join(', '))
if (!write) {
  console.log('· would add the device ' + name + ' (' + root + ') to ' + config.zone.host + ' and switch it on for ' + agent.agent_id + '. Run again with --write to do this.')
  process.exit(0)
}
const { device, access_url } = await owner.call('control-panel', 'executor.device.create', {
  name, profiles: { default: { workdir_roots: [root], ops: ['open_stream', 'describe', 'exec', 'read', 'write', 'edit', 'mkdir', 'stat', 'rename', 'remove', 'query', 'cancel'], env: {} } },
})
writeFileSync(file, access_url + '\n', { mode: 0o600, flag: 'wx' })
const runtime = 'exec-' + device.executor_id
await owner.call('control-panel', 'agent.update', { agent_id: agent.agent_id, runtimes: { [runtime]: { enabled: true } } })
console.log(runtime + '  ' + name + '\nThe access URL is in ' + file + ': start the Agent daemon of the device with it, then delete the file.')
