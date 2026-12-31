import { deepEqual, equal } from 'node:assert/strict'
import type { CommandDefinition, CommandGrant, DelegatedMacro, MacroCommand, WorkspaceCommands } from '../../src/app/aiworkspace/api/types.ts'
import { accountHint, commandKey, conflictingNodeGrants, deviceKey, deviceOptions, grantRows, missingRepositories, newGrant, nodeProfileId, onlyRepositories, publication, setupGroups, setupRest, type DeviceChoice } from '../../src/app/aiworkspace/ui/wish/commandGrants.ts'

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

Deno.test('of the devices a parameter chooses among one approved is enough, the others are not published', () => {
  const linux = { id: 'external.run', version: 1, resource: 'linux', max_calls: 1 }
  const mac = { ...linux, resource: 'macos' }
  const wish = macro('run', linux, mac)
  wish.draft!.params = [{ name: 'runtime', type: 'resource', command: 'external.run', title: 'Runtime' }]
  wish.draft!.missing = []
  const data = workspace(wish)
  data.catalog.push(definition('external.run', 'external'))
  data.grants.push({ ...linux, binding: { runtime_id: 'dev' }, agent: 'worker', schedule: false })
  deepEqual(publication(data, wish).commands.map((c) => c.resource), ['linux'])
  equal(publication(data, wish).missing.size, 0)
  data.grants.pop()
  wish.draft!.missing = [linux, mac]
  deepEqual([...publication(data, wish).missing], [linux, mac].map(commandKey))
})

Deno.test('node profiles use the full Agent DID and account hints require a single personal home', async () => {
  equal(await nodeProfileId('did:web:jarvis.test.buckyos.io'), 'agent-a9e3ceae1cd7')
  equal(await nodeProfileId(''), '')
  equal(accountHint(['/home/dev/']), 'dev')
  equal(accountHint(['/Users/tester']), 'tester')
  equal(accountHint(['C:\\Users\\Bob']), 'Bob')
  for (const roots of [['/home/dev/build'], ['/home/dev', '/home/other'], ['/Users/Shared'], ['/home/root'], ['C:/Users/Administrator'], ['/srv/apps']]) {
    equal(accountHint(roots), undefined)
  }
})

Deno.test('device defaults respect isolation and repository scope, and leave ambiguous choices open', () => {
  const node: DeviceChoice = { default: true, fields: { runtime_id: 'host', node_did: 'did:dev:ood', profile_id: 'agent-123', name: 'OOD' }, isolated: false }
  const dev: DeviceChoice = { default: false, fields: { runtime_id: 'one', executor_id: '1', profile_id: 'dev', name: 'One' }, isolated: true, repos: ['org/a'] }
  const dv: DeviceChoice = { ...dev, fields: { ...dev.fields, runtime_id: 'two', executor_id: '2' }, repos: ['org/a', 'org/b'] }
  const all = [node, dev, dv]
  deepEqual(deviceOptions(all, false, ['org/a']).options, [node])
  equal(deviceOptions(all, true, ['org/a']).recommended, undefined)
  equal(deviceOptions(all, true, ['Org/B']).recommended, dv)
  equal(deviceOptions(all, true, ['org/c']).recommended, undefined)
  dev.default = true
  equal(deviceOptions(all, true, ['org/a']).recommended, dev)
  equal(deviceOptions(all, true, ['org/b']).recommended, dv)
  const host = { ...node, isolated: undefined }
  equal(deviceOptions([host], true, ['org/a']).recommended, host)
  equal(deviceOptions([host, dev], true, ['org/a']).recommended, dev)
  const isolated = { ...node, isolated: true, repos: ['org/a'] }
  equal(deviceOptions([isolated], false, ['org/a']).recommended, undefined)
  equal(deviceOptions([isolated], true, ['org/a']).recommended, isolated)
  equal(deviceOptions([isolated], true, ['org/b']).recommended, undefined)
  const missing = { ...host, missingGrant: true }
  equal(deviceOptions([missing], true, ['org/a']).recommended, missing)
  equal(deviceOptions([missing, dev], true, ['org/a']).recommended, dev)
  const pending: DeviceChoice = { ...isolated, missingGrant: true, setup: { agent_id: 'worker', node_id: 'ood', kind: 'coding', manage: true } }
  const shared = { ...pending, isolated: false, missingGrant: false }
  equal(deviceOptions([node, shared], true, ['org/a']).recommended, shared)
  deepEqual(deviceOptions([node, shared], false, ['org/a']).options, [node])
  equal(deviceOptions([shared], true, ['org/b']).recommended, undefined)
  equal(deviceOptions([pending, dev], true, ['org/a']).recommended, dev)
  equal(deviceOptions([pending], true, ['org/a']).recommended, pending)
  equal(deviceKey(pending), 'id:host:agent-123')
  equal(deviceKey(host), 'id:host')
})

Deno.test('GitHub and coding can share an account on distinct profiles without claiming isolation', () => {
  const catalog = ['coding', 'github'].map((kind) => ({
    ...definition(kind, kind), resource_schema: { type: 'object', properties: { runtime_id: { type: 'string' } } },
  }))
  const node = { node_did: 'did:dev:ood', account: 'alice', profile_id: 'gh', isolated: false }
  const github = { ...grant, id: 'github', binding: node }
  const conflict = (patch: Partial<typeof node>) =>
    conflictingNodeGrants([github, { ...grant, id: 'coding', binding: { ...node, ...patch } }], catalog)
  equal(conflict({ account: 'builder' }), true)
  const managed = 'aiws-ws-' + 'a'.repeat(32)
  equal(conflict({ profile_id: managed }), false)
  equal(conflict({ profile_id: managed, isolated: true }), true)
  equal(conflict({ profile_id: 'build' }), true)
  equal(conflict({ profile_id: 'build', isolated: true }), true)
  equal(conflict({ profile_id: 'build', isolated: true, account: 'builder' }), false)
  equal(conflict({ profile_id: 'build', account: 'builder' }), false)
  equal(conflict({ node_did: 'did:dev:other' }), false)
})

Deno.test('repository suggestions only add missing dependencies to the explicit scope', () => {
  const granted = ['team/app', 'team/tools']
  const asked = ['Team/App', 'Team/SDK', 'team/sdk']
  deepEqual(missingRepositories(asked, granted), ['Team/SDK'])
  deepEqual(missingRepositories([], granted), [])
  deepEqual(granted, ['team/app', 'team/tools'])
})

Deno.test('setup covers development only, GitHub only and mixed workspaces: what it cannot bind is listed, never dropped', () => {
  const device = (id: string, kind: string, effect = 'read') => ({ ...definition(id, kind), device: true, effect, resource_schema: { type: 'object', properties: { runtime_id: { type: 'string' } } } })
  const catalog = [device('external.run', 'external', 'external'), device('file.copy', 'transfer', 'external'), device('github.issues', 'github'), device('github.merge', 'github', 'external'), device('coding.build', 'coding', 'external')]
  const need = (id: string, resource: string): MacroCommand => ({ id, version: 1, resource, max_calls: 1 })
  const asked = (wish_id: string, ...commands: MacroCommand[]) => ({ ...macro(wish_id, ...commands), draft_digest: wish_id })
  const run = asked('develop', need('external.run', 'dev'))
  const copy = asked('deliver', need('external.run', 'dev'), need('file.copy', 'package'))
  const sync = asked('sync', need('github.issues', 'github'))
  const merge = asked('merge', need('github.merge', 'github'))
  const release = asked('release', need('github.merge', 'github'), need('external.run', 'dev'))
  const plain = asked('tidy')
  const steps = (...macros: DelegatedMacro[]) => {
    const data = { ...workspace(...macros), catalog, grants: [] }
    const groups = setupGroups(data)
    return [Object.fromEntries([...groups].map(([key, list]) => [key, list.map((m) => m.wish_id)])), setupRest(data, groups).map((m) => m.wish_id)]
  }
  deepEqual(steps(run, copy, plain), [{ workspace: ['tidy'] }, ['develop', 'deliver']])
  deepEqual(steps(sync, merge), [{ read: ['sync'], write: ['merge'] }, []])
  deepEqual(steps(run, sync, release, plain), [{ read: ['sync'], workspace: ['tidy'] }, ['develop', 'release']])
  // only a released macro whose devices are all granted is reviewed by its repositories alone
  const granted = (m: DelegatedMacro) => ({ ...workspace(m), catalog, grants: m.draft!.commands.map((c) => ({ ...c, agent: 'worker', binding: {}, schedule: false })) })
  const opened = (m: DelegatedMacro): DelegatedMacro => ({ ...m, release: { ...m.draft!, can_schedule: false, release_id: 'r', version: 1, state: 'open', created_by: 'alice', created_at: '' } })
  equal(onlyRepositories(granted(sync), sync), false)
  equal(onlyRepositories(granted(sync), opened(sync)), true)
  equal(onlyRepositories({ ...granted(sync), grants: [] }, opened(sync)), false)
  equal(onlyRepositories(granted(release), opened(release)), false)
})
