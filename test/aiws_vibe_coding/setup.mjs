import { cpSync, existsSync, mkdtempSync, readdirSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { GitHub, load, options, repoPath } from './env.mjs'

const { config: path, write } = options()
const config = load(path)
const gh = new GitHub(config)
const plan = []
const step = (text, work) => plan.push([text, work])

for (const alias of ['app', 'sdk']) {
  const repo = repoPath(config, alias)
  const { name, base } = config.github.repos[alias]
  const seen = gh.run(['repo', 'view', repo, '--json', 'nameWithOwner,isEmpty,hasIssuesEnabled,viewerPermission,visibility'])
  if (!seen.ok) {
    console.log('✗ ' + repo + ' cannot be read: create it in the test organization (public, so that build attestations work), give the test account write access, then run this again. ' + seen.err.trim())
    process.exitCode = 1
    continue
  }
  const info = JSON.parse(seen.out)
  if (!info.hasIssuesEnabled) {
    console.log('✗ ' + repo + ' has Issues switched off: switch them on in its settings.')
    process.exitCode = 1
  }
  if (info.isEmpty) {
    step('push the first commit of ' + repo + ' to ' + base, () => {
      const dir = mkdtempSync(join(tmpdir(), 'aiws-setup-'))
      try {
        const source = fileURLToPath(new URL('./repos/' + name, import.meta.url))
        if (!existsSync(source)) throw Error('No fixture for ' + name)
        for (const entry of readdirSync(source)) cpSync(join(source, entry), join(dir, entry), { recursive: true })
        gh.git(dir, ['init', '--quiet', '--initial-branch', base])
        gh.git(dir, ['add', '--all'])
        gh.git(dir, ['-c', 'user.name=AIWS acceptance', '-c', 'user.email=acceptance@example.invalid', 'commit', '--quiet', '--message', 'Acceptance fixture'])
        gh.push(repo, dir, base)
      } finally {
        rmSync(dir, { recursive: true, force: true })
      }
    })
    step('open Issue 1 of ' + repo + ', the same number in both repositories', () => gh.write(repo, ['issue', 'create', '--title', 'Exported logs carry no version'], 'A log export does not say which version wrote it.\n\nThis Issue stays open: the acceptance runs read it.\n'))
  } else {
    const head = gh.run(['api', 'repos/' + repo + '/git/ref/heads/' + base, '--jq', '.object.sha'])
    if (!head.ok) {
      console.log('✗ ' + repo + ' has no branch ' + base)
      process.exitCode = 1
    }
    const first = gh.issues(repo).find((one) => one.number === 1)
    if (!first) {
      console.log('✗ Issue 1 of ' + repo + ' is not an Issue: the same-number case needs it, use fresh repositories.')
      process.exitCode = 1
    } else if (first.state !== 'open') step('reopen Issue 1 of ' + repo, () => gh.write(repo, ['issue', 'reopen', '1']))
  }
}

if (!plan.length) console.log(process.exitCode ? 'Nothing can be prepared yet.' : 'Both repositories are ready.')
for (const [text, work] of plan) {
  if (write) work()
  console.log((write ? '✓ ' : '· would ') + text)
}
if (plan.length && !write) console.log('Run again with --write to do this.')
