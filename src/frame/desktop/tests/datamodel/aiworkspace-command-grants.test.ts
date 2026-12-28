import { deepEqual, equal } from 'node:assert/strict'
import type { CommandDefinition, CommandGrant, DelegatedMacro, MacroCommand, WorkspaceCommands } from '../../src/app/aiworkspace/api/types.ts'
import { commandKey, grantRows, newGrant, publication } from '../../src/app/aiworkspace/ui/wish/commandGrants.ts'

const read = { id: 'bucket.ls', version: 1, resource: 'project', max_calls: 2 }
const task = { id: 'task.get', version: 1, resource: 'project', max_calls: 1 }
const agent = { agent_id: 'worker', did: 'did:example:worker' }
const grant: CommandGrant = { ...read, agent: agent.agent_id, binding: { target: 'obj://bucket/project/releases/' }, schedule: true }
function definition(id: string, resource_kind: string): CommandDefinition {
  return { id, version: 1, resource_kind, effect: 'read', triggers: ['manual', 'schedule'], max_calls: 4, timeout_ms: 1000, max_result_bytes: 4000, resource_schema: { type: 'object' }, input_schema: {}, output_schema: {} }
}
function macro(wish_id: string, ...commands: MacroCommand[]): DelegatedMacro {
  return { wish_id, declared: true, manage: true, runner: 'owner', draft: { commands, params: [], confirm: false } }
}
function workspace(...macros: DelegatedMacro[]): WorkspaceCommands {
  return { agents: [agent], grants: [grant], macros, revision: 'v1', catalog: [definition(read.id, 'bucket'), definition(task.id, 'task')] }
}

Deno.test('workspace grants combine shared requests by version and alias, keeping removable grants visible', () => {
  const one = macro('one', read, task)
  one.release = { commands: [read], params: [], confirm: true, can_schedule: false, release_id: 'r1', version: 1, state: 'open', created_by: 'alice', created_at: '' }
  const two = macro('two', { ...read, max_calls: 3 }, { ...read, resource: 'logs' }, { ...task, version: 2 })
  const data = workspace(one, two)
  data.grants.push({ ...grant, resource: 'unused' })
  const rows = grantRows(data)
  equal(rows.length, 5)
  deepEqual(rows[0].macros, [one, two])
  equal(rows[0].request.max_calls, 3)
  equal(rows[3].definition, undefined)
  deepEqual(rows[4].macros, [])
  deepEqual([...publication(data, one).missing], [commandKey(task)])
  deepEqual([...publication(data, two).missing], two.draft!.commands.map(commandKey))
})

Deno.test('prefill never shares a different resource type or enables a schedule', () => {
  const data = workspace()
  deepEqual(newGrant(data, task, data.grants).binding, {})
  deepEqual(newGrant(data, { ...read, resource: 'new' }, data.grants).binding, {})
  const selected = newGrant(data, read, data.grants)
  deepEqual(selected.binding, grant.binding)
  equal(selected.schedule, false)
  data.agents.push({ agent_id: 'observer', did: 'did:example:observer' })
  equal(newGrant(data, task, data.grants).agent, '')
})

Deno.test('publication uses each macro’s own cap and requires one Agent and a live contract', () => {
  const wish = macro('check', read, task)
  const data = workspace(wish)
  data.grants = [{ ...grant, max_calls: 4 }, { ...task, binding: { task_id: 'media' }, agent: 'observer', schedule: false }]
  const preview = publication(data, wish)
  equal(preview.commands[0].max_calls, 2)
  deepEqual(preview.agents, ['worker', 'observer'])
  equal(preview.missing.size, 0)
  data.catalog.pop()
  deepEqual([...publication(data, wish).missing], [commandKey(task)])
})
