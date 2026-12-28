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
  const commands = (macro.draft?.commands ?? []).map((need) => {
    const key = commandKey(need)
    const contract = definitionOf(data.catalog, need)
    const grant = data.grants.find((item) => commandKey(item) === key)
    if (!contract || !grant || Math.min(grant.max_calls, contract.max_calls) < need.max_calls) missing.add(key)
    if (grant) agents.add(grant.agent)
    return { ...need, binding: grant?.binding, timeout_ms: contract?.timeout_ms, effect: contract?.effect }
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
