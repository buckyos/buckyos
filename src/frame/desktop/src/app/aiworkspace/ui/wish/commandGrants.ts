import type { CommandDefinition, CommandGrant, DelegatedMacro, MacroCommand, WorkspaceCommands } from '../../api/types'

export function commandKey(command: MacroCommand): string {
  return JSON.stringify([command.id, command.version, command.resource])
}

export function definitionOf(catalog: CommandDefinition[], command: MacroCommand) {
  return catalog.find((entry) => entry.id === command.id && entry.version === command.version)
}

export function callsRequested(macro: DelegatedMacro, key: string) {
  const all = [...(macro.draft?.commands ?? []), ...(macro.release?.commands ?? [])]
  return Math.max(0, ...all.filter((need) => commandKey(need) === key).map((need) => need.max_calls))
}

export function grantRows(data: WorkspaceCommands) {
  const rows = new Map<string, { request: MacroCommand; definition?: CommandDefinition; macros: Map<string, DelegatedMacro> }>()
  const add = (command: MacroCommand, macro?: DelegatedMacro) => {
    const key = commandKey(command)
    const row = rows.get(key) ?? { request: { ...command, max_calls: 0 }, definition: definitionOf(data.catalog, command), macros: new Map<string, DelegatedMacro>() }
    if (macro) {
      row.request.max_calls = Math.max(row.request.max_calls, command.max_calls)
      row.macros.set(macro.wish_id, macro)
    }
    rows.set(key, row)
  }
  for (const macro of data.macros) {
    for (const command of macro.draft?.commands ?? []) add(command, macro)
    for (const command of macro.release?.commands ?? []) add(command, macro)
  }
  for (const grant of data.grants) add(grant)
  return [...rows].map(([key, row]) => ({ ...row, key, macros: [...row.macros.values()] }))
}

export function publication(data: WorkspaceCommands, macro: DelegatedMacro) {
  const agents = new Set<string>()
  const missing = new Set((macro.draft?.missing ?? []).map(commandKey))
  const granted = (need: MacroCommand) => data.grants.some((item) => commandKey(item) === commandKey(need))
  // of the devices a parameter chooses among, those not approved are not part of what is published
  const spare = (need: MacroCommand) => !missing.has(commandKey(need)) && !granted(need) &&
    (macro.draft?.params ?? []).some((param) => param.type === 'resource' && param.command === need.id) &&
    macro.draft!.commands.some((other) => other.id === need.id && granted(other))
  const commands = (macro.draft?.commands ?? []).filter((need) => !spare(need)).map((need) => {
    const key = commandKey(need)
    const contract = definitionOf(data.catalog, need)
    const grant = data.grants.find((item) => commandKey(item) === key)
    if (!contract || !grant || Math.min(grant.max_calls, contract.max_calls) < need.max_calls) missing.add(key)
    if (grant) agents.add(grant.agent)
    const execution: MacroCommand['execution'] = !contract ? undefined : contract.device === false ? 'krpc'
      : contract.resource_kind === 'external' ? 'external' : contract.resource_kind === 'transfer' ? 'transfer' : 'job'
    const timeout = grant?.binding.timeout_ms
    return { ...need, execution, binding: grant?.binding, timeout_ms: typeof timeout === 'number' ? timeout : contract?.timeout_ms, effect: contract?.effect }
  })
  return { commands, missing, agents: [...agents] }
}

export function newGrant(data: WorkspaceCommands, request: MacroCommand, selected: CommandGrant[]): CommandGrant {
  const { id, version, resource, max_calls } = request
  const kind = definitionOf(data.catalog, request)?.resource_kind
  const same = selected.find((grant) => grant.resource === resource && definitionOf(data.catalog, grant)?.resource_kind === kind)
  return {
    id, version, resource, max_calls, binding: same?.binding ?? {},
    agent: same?.agent ?? (data.agents.length === 1 ? data.agents[0].agent_id : ''), schedule: false,
  }
}

export function deviceKind(def?: CommandDefinition): 'github' | 'coding' | null {
  const kind = def?.resource_kind
  return def?.version === 1 && (kind === 'github' || kind === 'coding') && def.resource_schema?.properties?.runtime_id ? kind : null
}

export function needsDeviceSetup(macro: DelegatedMacro | null | undefined) {
  const missing = macro?.draft?.missing ?? []
  return macro?.runner === 'owner' && !macro.release && !macro.versions?.length && !macro.runners?.length &&
    missing.length > 0 && missing.every((cmd) => cmd.version === 1 && /^(github|coding)\./.test(cmd.id))
}

/** What the setup steps can bind on their own, by what it is for. The rest is in `setupRest`. */
export function setupGroups(data: WorkspaceCommands) {
  const groups = new Map<string, DelegatedMacro[]>()
  for (const macro of data.macros) {
    if (!macro.draft || !macro.draft_digest) continue
    const commands = macro.draft.commands
    const contracts = commands.map((command) => definitionOf(data.catalog, command))
    if (contracts.some((def, i) => !deviceKind(def) || !def || def.max_calls < commands[i].max_calls)) continue
    const coding = commands.find((_, i) => deviceKind(contracts[i]) === 'coding')
    const group = coding ? 'coding:' + coding.resource : !commands.length ? 'workspace' : contracts.every((def) => def?.effect === 'read') ? 'read' : 'write'
    if (!groups.has(group)) groups.set(group, [])
    groups.get(group)!.push(macro)
  }
  const order = (key: string) => key === 'read' ? 0 : key === 'workspace' ? 1 : key === 'write' ? 3 : 2
  return new Map([...groups].sort(([a], [b]) => order(a) - order(b)))
}

/** The macros the setup steps leave out: some command of theirs names a program, an account or a folder nobody can guess. */
export function setupRest(data: WorkspaceCommands, groups: ReturnType<typeof setupGroups>): DelegatedMacro[] {
  const covered = new Set([...groups.values()].flat())
  return data.macros.filter((macro) => !covered.has(macro) && !!macro.draft?.commands.length)
}

/** Every command of the macro runs on a GitHub or development device that is granted: only its repositories may be missing. */
export function onlyRepositories(data: WorkspaceCommands, macro: DelegatedMacro): boolean {
  const commands = macro.release && macro.draft?.commands
  return !!commands && commands.length > 0 && commands.every((cmd) =>
    deviceKind(definitionOf(data.catalog, cmd)) && data.grants.some((g) => commandKey(g) === commandKey(cmd)))
}

export interface DeviceChoice {
  fields: { runtime_id: string; name: string; profile_id: string; node_did?: string; executor_id?: string; os?: string }
  isolated?: boolean
  missingGrant?: boolean
  workdir_root?: string
  legacy?: boolean
  setup?: { agent_id: string; node_id: string; kind: 'github' | 'coding'; manage: boolean; needs_registration?: boolean }
  default: boolean
  repos?: string[]
  account?: string
}

export async function nodeProfileId(did: string) {
  if (!did || !globalThis.crypto?.subtle) return ''
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(did)))
  return 'agent-' + Array.from(digest.subarray(0, 6), (byte) => byte.toString(16).padStart(2, '0')).join('')
}

export function accountHint(roots?: string[]) {
  if (roots?.length !== 1) return
  const name = roots[0].replaceAll('\\', '/').match(/^(?:\/home|\/Users|[a-z]:\/Users)\/([a-z0-9_][a-z0-9_.-]*)\/?$/i)?.[1]
  if (name && !/^(root|administrator|system|public|shared|default|guest)$/i.test(name)) return name
}

export function missingRepositories(requested: string[], allowed: string[]) {
  const seen = new Set(allowed.map((s) => s.toLowerCase()))
  return requested.filter((repo) => {
    const key = repo.toLowerCase()
    if (seen.has(key)) return false
    seen.add(key)
    return true
  })
}

export function deviceKey(d: DeviceChoice) {
  return 'id:' + d.fields.runtime_id + (d.setup ? ':' + d.fields.profile_id : '')
}

export function deviceOptions(choices: DeviceChoice[], coding: boolean, repos: string[]) {
  const options = choices.filter((d) => d.setup ? d.setup.kind === (coding ? 'coding' : 'github') : d.isolated === undefined || d.isolated === coding)
  const matching = options.filter(({ repos: allowed }) => !allowed || repos.every((repo) => allowed.includes(repo.toLowerCase())))
  const available = matching.filter((d) => !d.missingGrant)
  const known = available.filter((d) => d.isolated !== undefined)
  const preferred = available.filter((d) => coding ? d.fields.executor_id : d.fields.node_did)
  const candidates = known.length ? known : preferred.length ? preferred : available.length ? available : matching
  const recommended = candidates.length === 1 ? candidates[0] : candidates.find((d) => d.default)
  return { options, recommended, matching }
}

export function selectedDevice(options: DeviceChoice[], binding: CommandGrant['binding']) {
  const target = 'node_did' in binding ? 'node_did' : 'executor_id'
  return options.find(({ fields }) => fields.runtime_id === binding.runtime_id && !!fields[target] && fields[target] === binding[target] &&
    (!fields.profile_id || fields.profile_id === binding.profile_id))
}

export function isManagedNodeBinding(binding: CommandGrant['binding']) {
  return !!binding.node_did && typeof binding.profile_id === 'string' && /^aiws-ws-[0-9a-f]{32}$/.test(binding.profile_id)
}

export function conflictingNodeGrants(grants: CommandGrant[], catalog: CommandDefinition[]) {
  const github = grants.filter((g) => g.binding.node_did && deviceKind(definitionOf(catalog, g)) === 'github')
  return grants.some((g) => g.binding.node_did && deviceKind(definitionOf(catalog, g)) === 'coding' &&
    github.some(({ binding }) => binding.node_did === g.binding.node_did &&
      ((binding.profile_id && binding.profile_id === g.binding.profile_id) ||
        (binding.account && binding.account === g.binding.account && (g.binding.isolated !== false || !isManagedNodeBinding(g.binding))))))
}
