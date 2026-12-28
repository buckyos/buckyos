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

const expected = ['github.status', 'github.issues', 'github.pulls', 'github.pull', 'github.prepare', 'github.bundle', 'github.accept', 'github.push', 'github.issue', 'github.propose', 'github.review', 'github.candidate', 'github.snapshot', 'coding.analyze', 'coding.develop', 'coding.verify', 'coding.test']
for (const name of ['devices', 'flow']) await check(name + ' workspace command catalog', async () => {
  const workspace_id = config.workspaces[name]
  if (!/^ws_[a-z0-9_-]+$/i.test(workspace_id)) throw Error('create and pin both workspaces first')
  const { catalog, agents, macros } = await owner.call('aiworkspace', 'macro.commands', { workspace_id })
  if (!agents.some((a) => config.zone.agent ? a.agent_id === config.zone.agent : agents.length === 1)) throw Error('set zone.agent')
  if (catalog.some((c) => c.id === 'executor.exec')) throw Error('unsafe catalog')
  const missing = expected.filter((id) => !catalog.some((c) => c.id === id && c.version === 1))
  if (missing.length) throw Error('missing commands: ' + missing.join(', '))
  if (name === 'flow' && macros.filter((m) => m.declared).length !== 15) throw Error('upgrade the workbench template to the version declaring controlled commands')
  return workspace_id
})
let devices = []
await check('registered devices', async () => {
  devices = (await owner.call('control-panel', 'executor.device.list', {})).devices
  return devices.length + ' registered'
})
const used = new Set()
for (const [role, wanted] of Object.entries(config.devices))
  await check('device ' + role, () => {
    if (!wanted.runtime || used.has(wanted.runtime)) throw Error('device runtime must be unique and configured')
    used.add(wanted.runtime)
    const b = wanted.binding
    if (!b.account || /^(root|administrator|system)$/i.test(b.account) || b.isolated !== (role !== 'ood1')) throw Error('unsafe binding')
    const { device, online } = devices.find(({ device }) => device.executor_id === b.executor_id) ?? {}
    if (!device || !online) throw Error('device missing or offline')
    const profile = device.profiles[b.profile_id]
    if (!profile?.ops.includes('aiws_job') || profile.ops.includes('exec')) throw Error('need a dedicated AIWS job profile')
    if ((profile.env.AIWS_ISOLATED === '1') !== b.isolated) throw Error('isolation policy mismatch')
    const same = (actual, expected) => actual?.split(',').sort().join(',') === expected.sort().join(',')
    if (!same(profile.env.AIWS_REPOS, config.github.allow.map((repo) => repo.toLowerCase())) ||
        !same(profile.env.AIWS_WORKSPACES, [config.workspaces.flow, config.workspaces.devices])) throw Error('device resource authorization differs from the test plan')
    const tools = wanted.commands
    if (!wanted.shell || tools.some((name) => !['git', 'codex', 'claude', 'gh'].includes(name))) throw Error('invalid tool check')
    const probe = command(wanted.shell, { input: 'set -e\nuname -s\n' + tools.map((name) => name + ' --version').join('\n') + '\n' })
    if (!probe.ok) throw Error(probe.err)
    const platform = probe.out.startsWith('Darwin') ? 'macos' : probe.out.startsWith('Linux') ? 'linux' : 'windows'
    if (b.os !== platform) throw Error('platform mismatch')
    if (!config.rehearsal && /rehearsal/i.test(probe.out)) throw Error('stand-in installed')
    return [device.name, b.profile_id, b.account, probe.out.trim()].join(' · ')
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
