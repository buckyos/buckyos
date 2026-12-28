import { archive, command, GitHub, load, options, redact, repoPath, Zone } from './env.mjs'

const { config: path, run } = options()
const config = load(path)
const results = []

async function check(name, work) {
  try {
    results.push({ name, ok: true, detail: redact((await work()) ?? '') })
  } catch (error) {
    results.push({ name, ok: false, detail: redact(error.message) })
  }
  const { ok, detail } = results.at(-1)
  console.log((ok ? '✓ ' : '✗ ') + name + (detail ? '  ' + detail : ''))
}

const zones = {}
for (const who of ['owner', 'developer', 'observer'])
  await check('sign in as ' + who, async () => {
    zones[who] = await new Zone(config, who).login()
    return zones[who].who.user
  })
const owner = zones.owner
if (owner) {
  await check('NFS answers', async () => {
    const status = await owner.nfs()
    if (status !== 200) throw Error('HTTP ' + status)
  })
  await check('AI Workspace answers', async () => {
    const { workspaces } = await owner.call('aiworkspace', 'ws.list', {})
    return workspaces.length + ' workspaces'
  })
  await check('the workbench template is preinstalled', async () => {
    const { packages } = await owner.call('aiworkspace', 'ext.list_library', {})
    const found = packages.find((one) => one.pkg_id === 'vibe-coding.buckyos.bns.did')
    if (!found) throw Error('vibe-coding.buckyos.bns.did is not in the library')
    return found.version
  })
}

let devices = []
await check('the devices of the Agent', async () => {
  if (!owner) throw Error('the owner is not signed in')
  const { workspaces } = await owner.call('aiworkspace', 'ws.list', {})
  const mine = workspaces.find((one) => one.owner)
  if (!mine) throw Error('the owner has no workspace yet: create an empty one to look through')
  const commands = [...new Set(Object.values(config.devices).flatMap((one) => one.commands))]
  const answer = await owner.call('aiworkspace', 'macro.devices', { workspace_id: mine.workspace_id, commands, refresh: true, ...(config.zone.agent ? { agent: config.zone.agent } : {}) })
  if (answer.ok === false) throw Error(JSON.stringify(answer.error))
  if (!answer.agent_id) throw Error('set zone.agent, the owner has several Agents: ' + answer.agents.map((one) => one.agent_id).join(', '))
  devices = answer.devices
  return devices.map((one) => one.runtime_id + ' ' + one.name).join(', ')
})
const used = new Map()
for (const [role, wanted] of Object.entries(config.devices))
  await check('device ' + role, () => {
    if (!wanted.runtime) throw Error('devices.' + role + '.runtime is not set')
    if (used.has(wanted.runtime)) throw Error('is the same device as ' + used.get(wanted.runtime))
    used.set(wanted.runtime, role)
    const seen = devices.find((one) => one.runtime_id === wanted.runtime)
    if (!seen) throw Error(wanted.runtime + ' is not among the devices of the Agent')
    if (!seen.online) throw Error(seen.name + ' is offline')
    if (!seen.exec) throw Error(seen.name + ' does not let the Agent run commands')
    const os = { linux: 'linux', windows: 'windows', macos: 'macos', ood1: 'linux' }[role]
    if (os && seen.os !== os) throw Error(seen.name + ' runs ' + seen.os)
    const missing = wanted.commands.filter((name) => seen.tools?.[name]?.present !== true)
    if (missing.length) throw Error(seen.name + ' lacks ' + missing.join(', '))
    const played = wanted.commands.filter((name) => /rehearsal/i.test(seen.tools[name].version ?? ''))
    if (played.length && !config.rehearsal) throw Error(played.join(', ') + ' on ' + seen.name + ' is a stand-in: install the real program')
    return [seen.name, seen.os, seen.arch, ...wanted.commands.map((name) => name + ' ' + (seen.tools[name].version ?? '')), 'checked ' + seen.checked_at].join(' · ')
  })

await check('the test account of the reviewer', () => new GitHub(config).read(['api', 'user', '--jq', '.login']))
if (!config.rehearsal)
  await check('the GitHub account of OOD1', () => {
    if (!config.devices.ood1.shell) throw Error('devices.ood1.shell is not set')
    const script = "gh api user --jq .login && gh api --paginate 'user/repos?per_page=100' --jq '.[] | select(.permissions.push) | .full_name'\n"
    const done = command(config.devices.ood1.shell, { input: script })
    if (!done.ok) throw Error('gh on OOD1: ' + done.err.trim())
    const [login, ...open] = done.out.trim().split('\n')
    if (login === new GitHub(config).read(['api', 'user', '--jq', '.login'])) throw Error(login + ' is also the test account of the reviewer: GitHub lets nobody request changes to their own pull request')
    const beyond = open.filter((one) => !config.github.allow.includes(one))
    if (beyond.length) throw Error(login + ' may write ' + beyond.length + ' repositories outside github.allow: sign OOD1 in with an account of its own')
    const missing = config.github.allow.filter((one) => !open.includes(one))
    if (missing.length) throw Error(login + ' may not write ' + missing.join(', '))
    return login
  })
for (const alias of ['app', 'sdk'])
  await check('repository ' + repoPath(config, alias), () => {
    const gh = new GitHub(config)
    const repo = repoPath(config, alias)
    const info = gh.json(['repo', 'view', repo, '--json', 'nameWithOwner,viewerPermission,hasIssuesEnabled'])
    if (!info.hasIssuesEnabled) throw Error('Issues are switched off')
    const refused = config.rehearsal ? [] : gh.refused(repo)
    if (refused.length) throw Error('the login of the test account may not write ' + refused.join(', ') + ': give it Contents, Issues, Pull requests and Actions of this repository')
    return info.viewerPermission + '  ' + config.github.repos[alias].base + ' ' + gh.read(['api', 'repos/' + repo + '/git/ref/heads/' + config.github.repos[alias].base, '--jq', '.object.sha'])
  })

const failed = results.filter((one) => !one.ok)
if (run) archive(config, run).write('preflight.json', { at: new Date().toISOString(), zone: config.zone.host, results })
console.log(failed.length ? failed.length + ' of ' + results.length + ' checks failed: the acceptance cannot start.' : 'All ' + results.length + ' checks passed. Nothing was written.')
process.exitCode = failed.length ? 1 : 0
