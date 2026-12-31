import { isDeepStrictEqual } from 'node:util'
import released from '../../src/tools/buckyos-agent/aiws-packages/vibe-coding/legacy/commands.json' with { type: 'json' }
import { macros } from '../../src/tools/buckyos-agent/aiws-packages/vibe-coding/src/macros.mjs'

/** What the macros of each build of the 0.1.x workbench declare: the last one preinstalled, and the trial that `make.ts --direct` stages from src/. */
export const workbenches = { '0.1.25': released, '0.1.26': macros }

export const ops = ['open_stream', 'describe', 'aiws_job', 'read', 'write', 'mkdir', 'stat', 'rename', 'remove', 'query', 'cancel']
const platforms = { ood1: 'linux', linux: 'linux', spare: 'linux', windows: 'windows', macos: 'macos', dv: 'linux' }
const argv = (value) => Array.isArray(value) && value.length && value.every((one) => typeof one === 'string' && one.trim())
const same = (actual, expected) => Array.isArray(actual) && isDeepStrictEqual([...actual].sort(), [...expected].sort())

export function selectCases(names, args) {
  if (!args.length) return names
  if (args.length !== 1 || !args[0].startsWith('--cases=')) throw Error('Use --cases=K01,K03 to run a subset')
  const only = args[0].slice('--cases='.length).split(',')
  const wanted = names.filter((one) => only.includes(one))
  if (wanted.length !== only.length) throw Error('Unknown, empty or repeated case in ' + args[0])
  return wanted
}

export function scopes(config) {
  const ids = [config.workspaces?.devices, config.workspaces?.flow]
  if (ids[0] === ids[1] || ids.some((id) => !/^ws_[a-z0-9_-]+$/i.test(id))) throw Error('Pin two distinct workspaces from workspace.mjs before enrolling or running')
  return ids
}

export function binding(config, role) {
  const b = config.devices?.[role]?.binding
  if (!Object.hasOwn(platforms, role) || !b?.profile_id || !/^[a-z0-9_-]{1,64}$/.test(b.profile_id) || !b.account?.trim() || /^(root|administrator|system)$/i.test(b.account.trim()) ||
      b.isolated !== (role !== 'ood1') || b.os !== platforms[role] || b.node_did) throw Error('Check devices.' + role + '.binding against config.example.json')
  if (Object.keys(b).some((key) => !['profile_id', 'account', 'isolated', 'os', 'executor_id', 'name'].includes(key))) throw Error('Unsupported property in devices.' + role + '.binding')
  const path = config.devices[role].path
  if (path != null && (b.os === 'windows' || typeof path !== 'string' || !path.split(':').every((dir) => /^\/[^'\n\r]*$/.test(dir)))) throw Error('devices.' + role + '.path needs absolute Unix directories separated by colons')
  return b
}

export function validatePlan(config, wanted = []) {
  scopes(config)
  if (config.dv_reset != null && (!Array.isArray(config.dv_reset) || (config.dv_reset.length && !argv(config.dv_reset)))) throw Error('dv_reset must be an argument list or []')
  const runtimes = new Set()
  const names = new Set()
  if (!same(Object.keys(config.devices), Object.keys(platforms))) throw Error('Configure the six dedicated devices from config.example.json')
  for (const [role, device] of Object.entries(config.devices)) {
    const b = binding(config, role)
    const { runtime, commands, shell } = device
    if (!b.executor_id || runtime !== 'exec-' + b.executor_id || runtimes.has(runtime) || names.has(b.name ?? runtime)) throw Error('Check devices.' + role + ' runtime, executor_id and unique name')
    runtimes.add(runtime)
    names.add(b.name ?? runtime)
    if (!argv(shell) || !argv(commands) || commands.some((name) => !['git', 'codex', 'claude', 'gh'].includes(name))) throw Error('Check devices.' + role + ' shell and commands')
  }
  if (wanted.some((key) => ['K02', 'V01', 'V06'].includes(key)) && !argv(config.faults)) throw Error('Configure faults for the GitHub failure tests')
  if (wanted.includes('V08') && (!argv(config.devices.linux.stop) || !argv(config.devices.linux.start))) throw Error('Configure linux.stop and linux.start for V08')
}

export function checkArchive(config, box, wanted = []) {
  const old = box.has('workspaces.json') ? box.read('workspaces.json') : {}
  for (const [key, file] of [['devices', 'devices-state.json'], ['flow', 'state.json']]) {
    const id = config.workspaces[key]
    const first = key === 'devices' ? 'K01' : 'V01'
    const needed = wanted.some((one) => (key === 'devices') === one.startsWith('K'))
    if (needed && !wanted.includes(first) && !box.has(file)) throw Error('Run ' + first + ' with this --run before continuing')
    if ((old[key] && old[key] !== id) || (box.has(file) && box.read(file).workspace_id !== id)) throw Error('The archived ' + key + ' workspace differs from this configuration')
  }
}

export async function workbenchPackage(owner) {
  const { packages } = await owner.call('aiworkspace', 'ext.list_library', {})
  const installed = packages.find((one) => one.pkg_id === 'vibe-coding.buckyos.bns.did')
  if (!Object.hasOwn(workbenches, installed?.version) || !installed.templates.some((t) => t.id === 'vibe-coding')) throw Error('Remove Vibe Coding from this library and install the workbench ' + Object.keys(workbenches).join(' or ') + ' by hand. It holds ' + (installed?.version ?? 'none'))
  return installed
}

/** The commands a workspace needs, against the catalog. The workbench has to be `version` as a whole, or one of them when none is named. */
export function checkCatalog({ catalog, macros, revision }, flow, version) {
  const declares = (one) => (key) => {
    const macro = macros.find((m) => m.wish_id === 'macro-' + key)
    return macro?.declared && isDeepStrictEqual(macro.draft?.commands, one[key].commands ?? [])
  }
  const builds = version ? [workbenches[version]] : Object.values(workbenches)
  const workbench = (flow && builds.find((one) => Object.keys(one).every(declares(one)))) || builds.at(-1)
  if (!revision || !Array.isArray(catalog) || catalog.some((c) => c.id === 'executor.exec')) throw Error('Missing or unsafe command catalog')
  if (flow && macros.length !== Object.keys(workbench).length) throw Error('Use a dedicated Vibe Coding workbench without extra macros')
  if (!flow && macros.some((one) => !['macro-status', 'macro-ood', 'macro-long', 'macro-slow', 'macro-collect'].includes(one.wish_id))) throw Error('Use the dedicated device test workspace')
  for (const [key, spec] of Object.entries(workbench)) {
    const needs = spec.commands ?? []
    if (flow && !declares(workbench)(key)) throw Error('The macros of this workspace are of no known workbench: the commands of ' + key + ' differ')
    for (const { id, version, max_calls } of needs) {
      const entry = catalog.find((one) => one.id === id && one.version === version)
      if (!entry?.device || !entry.triggers?.includes('manual') || !(entry.max_calls >= max_calls)) throw Error('Missing or incompatible command: ' + id)
      if (['sync', 'scan-pr'].includes(key) && (entry.effect !== 'read' || !entry.triggers.includes('schedule'))) throw Error('Scheduled reads unavailable for ' + id)
    }
  }
}

export async function ownerAgent(owner, config, agents) {
  const identity = agents.find((one) => config.zone.agent ? one.agent_id === config.zone.agent : agents.length === 1)
  if (!identity) throw Error('Set zone.agent to a workspace owner agent_id: ' + agents.map((one) => one.agent_id).join(', '))
  const agent = await owner.call('control-panel', 'agent.get', { agent_id: identity.agent_id })
  if (agent.agent_did !== identity.did || !agent.settings.enabled || agent.permission_mode !== 'read_write') throw Error('The selected Agent must be enabled and have read_write permission')
  return agent
}

export function checkRuntime(agent, runtime, b) {
  const assigned = agent?.settings.runtimes[runtime]
  const target = assigned?.target
  if (!assigned?.enabled || target?.kind !== 'executor' || target.executor_id !== b.executor_id ||
      (target.profile_id != null && target.profile_id !== b.profile_id)) throw Error('Agent is not assigned to ' + runtime + ' with profile ' + b.profile_id)
}

export function checkDevice(config, role, registered, agent) {
  const { runtime, binding: b } = config.devices[role]
  checkRuntime(agent, runtime, b)
  const { device, online } = registered.find(({ device }) => device.executor_id === b.executor_id) ?? {}
  if (!device?.enabled || !online) throw Error('device missing or offline')
  const profile = device.profiles[b.profile_id]
  if (Object.keys(device.profiles).length !== 1 || !same(profile?.ops, ops) || profile.workdir_roots.length !== 1) throw Error('Need a dedicated AIWS job profile for ' + b.profile_id)
  if (config.devices[role].path != null && config.devices[role].path !== profile.env?.PATH) throw Error('Profile PATH differs from the test plan')
  const { AIWS_ISOLATED, AIWS_REPOS, AIWS_WORKSPACES } = profile.env ?? {}
  if ((AIWS_ISOLATED === '1') !== b.isolated) throw Error('isolation policy mismatch')
  if (!same(AIWS_REPOS?.split(','), config.github.allow.map((repo) => repo.toLowerCase())) ||
      !same(AIWS_WORKSPACES?.split(','), scopes(config))) throw Error('device resource authorization differs from the test plan')
  const caps = online.capabilities
  if (!online.profiles.includes(b.profile_id) || caps.platform !== b.os || caps.identity_mode !== 'current_user' ||
      caps.os_session === 'uid:0' || !caps.file?.ready || !caps.command?.ready) throw Error('Check daemon profile, platform, user and file/command readiness')
  return { device, online }
}
