import type { CommandAgent, DelegatedMacro, MacroCommand, WorkspaceCommands } from '../../api/types'

export const isCustom = (name: string) => !name.includes('.')
/** The command line, when it says more than the name. */
export const lineOf = (command: MacroCommand) => (command.line && command.line !== command.name ? command.line : null)

/** A draft nobody can run yet: never published, or changed since. */
export const isUnpublished = (macro: DelegatedMacro) => Boolean(macro.draft) && (!macro.release || macro.outdated === true)

/** Publishing it is the owner's approval, not only new code: it was never published, or it asks for more than before. */
export function asksMore({ draft, release }: DelegatedMacro): boolean {
  if (!draft) return false
  if (!release || draft.missing?.length || draft.level > release.level) return true
  const before = new Set(release.commands.map((c) => c.name))
  return draft.commands.some((c) => !before.has(c.name))
}

export interface Approval {
  agent: CommandAgent | null
  /** The owner is asked: something is new, or another Agent is to run the macros. */
  asks: boolean
  /** The macros “allow” publishes. */
  publishes: DelegatedMacro[]
  /** Changed macros that need no approval: the owner publishes them when they are ready. */
  waiting: DelegatedMacro[]
  /** The Agent may only read, and a macro starts programs or writes files. */
  readOnly: boolean
}

export function approvalOf(data: WorkspaceCommands, agentId: string): Approval {
  const agent = data.agents.find((a) => a.agent_id === agentId) ?? null
  const asks = data.needs_consent || (data.level > 1 && agent !== null && agent.did !== data.agent?.did)
  const unpublished = data.macros.filter(isUnpublished)
  const publishes = asks ? unpublished.filter(asksMore) : []
  return {
    agent, asks, publishes, waiting: unpublished.filter((m) => !publishes.includes(m)),
    readOnly: agent?.read_only === true && data.commands.some((c) => c.custom || c.name === 'file.copy'),
  }
}

export interface CommandRow { id: number; name: string; line: string; /** The macros that use it: it stays in the table. */ usedBy: string[] }

/** The table to edit: what the owner entered, and the commands the macros ask for that have no line of their own yet. */
export function rowsOf(data: WorkspaceCommands): CommandRow[] {
  const used = new Map(data.commands.filter((c) => c.custom).map((c) => [c.name, c.macros.map((m) => m.title ?? '')]))
  const entered = data.table.map((c) => ({ name: c.name, line: lineOf(c) ?? '' }))
  const names = new Set(entered.map((c) => c.name))
  return [...entered, ...[...used.keys()].filter((name) => !names.has(name)).map((name) => ({ name, line: '' }))]
    .map((row, id) => ({ ...row, id, usedBy: used.get(row.name) ?? [] }))
}

export type RowProblem = 'dot' | 'name' | 'twice' | 'quote'

export function rowProblem(rows: CommandRow[], row: CommandRow): RowProblem | null {
  const name = row.name.trim()
  if (name.includes('.')) return 'dot'
  if (!/^[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}$/.test(name)) return 'name'
  if (rows.some((other) => other.id !== row.id && other.name.trim() === name)) return 'twice'
  let quote = ''
  for (const c of row.line) {
    if (quote) { if (c === quote) quote = '' } else if (c === '"' || c === "'") quote = c
  }
  return quote ? 'quote' : null
}

export const tableOf = (rows: CommandRow[]): MacroCommand[] => rows.map((row) => ({ name: row.name.trim(), line: row.line.trim() }))
