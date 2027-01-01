/* What 「命令授权」 asks the owner and what the table of custom commands accepts (ui/wish/commandGrants.ts).
 *
 *   deno test -A --no-check --no-lock --node-modules-dir=none --unstable-sloppy-imports tests/datamodel/aiworkspace-command-grants.test.ts */

import { deepEqual, equal } from 'node:assert/strict'
import type { CommandAgent, DelegatedMacro, WorkspaceCommand, WorkspaceCommands } from '../../src/app/aiworkspace/api/types.ts'
import { approvalOf, isUnpublished, lineOf, rowProblem, rowsOf, tableOf } from '../../src/app/aiworkspace/ui/wish/commandGrants.ts'

const jarvis: CommandAgent = { agent_id: 'jarvis', did: 'did:dev:jarvis', read_only: false }
const reader: CommandAgent = { agent_id: 'reader', did: 'did:dev:reader', read_only: true }

type Level = 1 | 2 | 3
const contract = (names: string[], level: Level) => ({ commands: names.map((name) => ({ name, line: name })), params: [], confirm: false, exclusive: false, level })
const levelOf = (names: string[]): Level => (names.some((n) => !n.includes('.')) ? 3 : 2)

function macro(wish_id: string, names: string[], published?: string[], missing: string[] = []): DelegatedMacro {
  return {
    wish_id, title: wish_id, declared: true, manage: true, runner: 'owner', agent_id: published ? jarvis.agent_id : null, draft_digest: `sha256:${wish_id}`,
    draft: { ...contract(names, levelOf(names)), missing }, outdated: Boolean(published),
    release: published ? { ...contract(published, levelOf(published)), release_id: `r-${wish_id}`, version: 1, state: 'open', created_by: 'alice', created_at: '', can_schedule: true } : null,
  } as DelegatedMacro
}

function workspace(macros: DelegatedMacro[], patch: Partial<WorkspaceCommands> = {}): WorkspaceCommands {
  const names = [...new Set(macros.flatMap((m) => m.draft?.commands.map((c) => c.name) ?? []))]
  const commands = names.map((name): WorkspaceCommand => ({
    name, line: name, custom: !name.includes('.'), allowed: true, changed: false, summary: null,
    macros: macros.filter((m) => m.draft?.commands.some((c) => c.name === name)).map((m) => ({ wish_id: m.wish_id, title: m.title ?? null })),
  } as WorkspaceCommand))
  return {
    revision: 'v1', level: macros.length ? Math.max(...macros.map((m) => m.draft?.level ?? 1)) as Level : 1, agent: jarvis, agents: [jarvis], commands, table: [], catalog: [],
    dev_mode: { enabled: true, can_enable: true }, needs_consent: false, macros, ...patch,
  } as WorkspaceCommands
}
const ids = (macros: DelegatedMacro[]) => macros.map((m) => m.wish_id)

Deno.test('the first approval publishes every macro of the workspace', () => {
  const data = workspace([macro('sync', ['gh'], undefined, ['gh']), macro('tidy', [])], { agent: null, needs_consent: true })
  const approval = approvalOf(data, 'jarvis')
  equal(approval.asks, true)
  deepEqual(ids(approval.publishes), ['sync', 'tidy'])
  deepEqual(approval.waiting, [])
})

Deno.test('new code alone asks nothing: the owner publishes it when it is ready', () => {
  const data = workspace([macro('sync', ['gh'], ['gh'])])
  const approval = approvalOf(data, 'jarvis')
  equal(approval.asks, false)
  deepEqual(approval.publishes, [])
  deepEqual(ids(approval.waiting), ['sync'])
})

Deno.test('one more command asks again, and leaves macros whose code merely changed to the owner', () => {
  const data = workspace([macro('sync', ['gh'], ['gh']), macro('build', ['gh', 'make'], ['gh'], ['make'])], { needs_consent: true })
  const approval = approvalOf(data, 'jarvis')
  deepEqual(ids(approval.publishes), ['build'])
  deepEqual(ids(approval.waiting), ['sync'])
})

Deno.test('a higher level asks again; fewer commands do not', () => {
  const up = approvalOf(workspace([macro('copy', ['file.copy', 'rsync'], ['file.copy'], ['rsync'])], { needs_consent: true }), 'jarvis')
  deepEqual(ids(up.publishes), ['copy'])
  const down = approvalOf(workspace([macro('copy', ['file.copy'], ['file.copy', 'rsync'])]), 'jarvis')
  deepEqual([down.asks, ids(down.waiting)], [false, ['copy']])
})

Deno.test('another Agent is an approval that publishes nothing', () => {
  const published = { ...macro('sync', ['gh'], ['gh']), outdated: false }
  const data = workspace([published], { agents: [jarvis, { ...reader, read_only: false }] })
  equal(approvalOf(data, 'jarvis').asks, false)
  const other = approvalOf(data, 'reader')
  deepEqual([other.asks, other.publishes, other.waiting], [true, [], []])
  equal(isUnpublished(published), false)
})

Deno.test('a read-only Agent cannot start programs or write files, and can do the rest', () => {
  const agents = [jarvis, reader]
  const readOnly = (...names: string[]) => approvalOf(workspace([macro('m', names)], { agents }), 'reader').readOnly
  equal(readOnly('gh'), true)
  equal(readOnly('file.copy'), true)
  equal(readOnly('system.info'), false)
  equal(readOnly(), false)
  equal(approvalOf(workspace([macro('m', ['gh'])], { agents }), 'jarvis').readOnly, false)
})

Deno.test('a line is shown only when it says more than the name', () => {
  equal(lineOf({ name: 'gh', line: 'gh' }), null)
  equal(lineOf({ name: 'workspace', line: 'aiws-workspace' }), 'aiws-workspace')
})

Deno.test('the table lists what the macros ask for next to what the owner entered', () => {
  const data = workspace([macro('Sync issues', ['gh', 'system.info']), macro('Build', ['workspace'])], { table: [{ name: 'workspace', line: 'aiws-workspace' }, { name: 'old', line: 'old' }] })
  deepEqual(rowsOf(data).map(({ name, line, usedBy }) => [name, line, usedBy]), [['workspace', 'aiws-workspace', ['Build']], ['old', '', []], ['gh', '', ['Sync issues']]])
  deepEqual(tableOf([{ id: 0, name: ' gh ', line: ' ', usedBy: [] }]), [{ name: 'gh', line: '' }])
})

Deno.test('a name has no dot and appears once, and quotes are closed', () => {
  const rows = (name: string, line = '') => [{ id: 0, name: 'gh', line: '', usedBy: [] }, { id: 1, name, line, usedBy: [] }]
  const problem = (name: string, line?: string) => { const all = rows(name, line); return rowProblem(all, all[1]) }
  equal(problem('make'), null)
  equal(problem('sh', `sh -c 'echo "it is"'`), null)
  equal(problem('gh.sync'), 'dot')
  equal(problem('my tool'), 'name')
  equal(problem(''), 'name')
  equal(problem('a'.repeat(65)), 'name')
  equal(problem('gh '), 'twice')
  equal(problem('sh', `sh -c 'echo`), 'quote')
})
