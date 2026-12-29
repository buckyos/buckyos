import { archive, command, GitHub, load, options, redact, repoPath, Zone } from './env.mjs'
import { checkArchive, checkCatalog, checkDevice, ownerAgent, validatePlan, workbenchPackage } from './plan.mjs'

const { config: path, run, rest, write } = options()
if (rest.length || write) throw Error('preflight.mjs --config FILE [--run RUN]')
const config = load(path)
validatePlan(config)
if (run) checkArchive(config, archive(config, run))
const results = []

function probeTools(device, script) {
  const os = device.binding.os
  const path = device.path ?? (os === 'macos' ? '/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin' : '/usr/local/bin:/usr/bin:/bin')
  const prefix = os === 'windows' ? '' : "export PATH='" + path + "'\n"
  return command(device.shell, { input: 'set -e\n' + prefix + script })
}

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
  await check('the workbench template is preinstalled', async () => (await workbenchPackage(owner)).version)
}

let agent
if (owner) {
  for (const name of ['devices', 'flow']) await check(name + ' workspace command catalog', async () => {
    const workspace_id = config.workspaces[name]
    const data = await owner.call('aiworkspace', 'macro.commands', { workspace_id })
    checkCatalog(data, name === 'flow')
    agent ??= await ownerAgent(owner, config, data.agents)
    if (!data.agents.some((one) => one.agent_id === agent.agent_id && one.did === agent.agent_did)) throw Error('workspaces must have the same owner Agent')
    return workspace_id + ' · ' + agent.agent_id
  })
  let devices = []
  await check('registered devices', async () => {
    devices = (await owner.call('control-panel', 'executor.device.list', {})).devices
    return devices.length + ' registered'
  })
  for (const [role, wanted] of Object.entries(config.devices))
    await check('device ' + role, () => {
      const { device, online } = checkDevice(config, role, devices, agent)
      const { binding: b, commands: tools } = wanted
      const uid = /^uid:([1-9]\d*)$/.exec(online.capabilities.os_session)?.[1]
      if (b.os !== 'windows' && !uid) throw Error('Check the daemon user')
      const identity = uid ? 'id -nu ' + uid + '\n' : ''
      const probe = probeTools(wanted, 'uname -s\n' + identity + tools.map((name) => name + ' --version').join('\n') + '\n')
      if (!probe.ok) throw Error(probe.err)
      if (uid && probe.out.split(/\r?\n/)[1] !== b.account) throw Error('Daemon OS account differs from the binding')
      const platform = probe.out.startsWith('Darwin') ? 'macos' : probe.out.startsWith('Linux') ? 'linux' : 'windows'
      if (b.os !== platform) throw Error('platform mismatch')
      if (!config.rehearsal && /rehearsal/i.test(probe.out)) throw Error('stand-in installed')
      return [device.name, b.profile_id, b.account, probe.out.trim()].join(' · ')
    })
}

let reviewer
if (results.every((one) => one.ok)) {
  await check('the test account of the reviewer', () => {
    reviewer = new GitHub(config).read(['api', 'user', '--jq', '.login'])
    if (!reviewer) throw Error('missing reviewer login')
    return reviewer
  })
  if (!config.rehearsal)
    await check('the GitHub account of OOD1', () => {
      if (!config.devices.ood1.shell) throw Error('devices.ood1.shell is not set')
      const script = "gh api user --jq .login && gh api --paginate 'user/repos?per_page=100' --jq '.[] | select(.permissions.push) | .full_name'\n"
      const done = probeTools(config.devices.ood1, script)
      if (!done.ok) throw Error('gh on OOD1: ' + done.err.trim())
      const [login, ...open] = done.out.trim().split(/\r?\n/)
      if (login === reviewer) throw Error(login + ' is also the test account of the reviewer: GitHub lets nobody request changes to their own pull request')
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
      if (info.nameWithOwner.toLowerCase() !== repo.toLowerCase()) throw Error('unexpected repository redirect')
      if (!config.rehearsal && !['ADMIN', 'MAINTAIN', 'WRITE'].includes(info.viewerPermission)) throw Error('The reviewer needs repository write access')
      return info.viewerPermission + '  ' + config.github.repos[alias].base + ' ' + gh.read(['api', 'repos/' + repo + '/git/ref/heads/' + config.github.repos[alias].base, '--jq', '.object.sha'])
    })
}

const failed = results.filter((one) => !one.ok)
if (run) archive(config, run).write('preflight.json', { at: new Date().toISOString(), zone: config.zone.host, results })
console.log(failed.length ? failed.length + ' of ' + results.length + ' checks failed: the acceptance cannot start.' : 'All ' + results.length + ' checks passed. Nothing was written.')
process.exitCode = failed.length ? 1 : 0
