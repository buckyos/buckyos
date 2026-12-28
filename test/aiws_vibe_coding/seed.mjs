import { appendFileSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { archive, GitHub, load, newRun, options, repoPath } from './env.mjs'

const { config: path, run: given, write } = options()
const config = load(path)
const run = given ?? newRun()
const gh = new GitHub(config)
const app = repoPath(config, 'app')
const sdk = repoPath(config, 'sdk')

console.log('Run ' + run)
const plan = [
  ['Issue in ' + app, app],
  ['Issue in ' + sdk, sdk],
  ['draft pull request in ' + sdk + ' from ' + run + '/draft', sdk],
  ['pull request for Review in ' + app + ' from ' + run + '/review', app],
]
if (!write) {
  for (const [text] of plan) console.log('· would create: ' + text)
  console.log('Run again with --run ' + run + ' --write to do this.')
  process.exit(0)
}

const box = archive(config, run)
const seeded = box.has('seed.json') ? box.read('seed.json') : { run, at: new Date().toISOString() }
const keep = (key, value) => {
  seeded[key] = value
  box.write('seed.json', seeded)
  console.log('✓ ' + key + '  ' + value.url)
}

function issue(key, repo, title, body) {
  const found = gh.issues(repo).find((one) => one.title === title)
  keep(key, found ?? { url: gh.write(repo, ['issue', 'create', '--title', title], body) })
}

function pull(key, alias, branch, title, change, more = []) {
  const repo = repoPath(config, alias)
  const { base } = config.github.repos[alias]
  const found = gh.pulls(repo).find((one) => one.head === branch)
  if (found) return keep(key, found)
  const dir = mkdtempSync(join(tmpdir(), 'aiws-seed-'))
  try {
    gh.clone(repo, dir)
    gh.git(dir, ['checkout', '--quiet', '-B', branch, 'origin/' + base])
    change(dir)
    gh.git(dir, ['add', '--all'])
    gh.git(dir, ['-c', 'user.name=AIWS acceptance', '-c', 'user.email=acceptance@example.invalid', 'commit', '--quiet', '--message', title])
    gh.push(repo, dir, branch)
    keep(key, { url: gh.write(repo, ['pr', 'create', '--base', base, '--head', branch, '--title', title, ...more], 'Seeded by the acceptance run ' + run + '.\n'), head: branch, sha: gh.git(dir, ['rev-parse', 'HEAD']) })
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

issue('app_issue', app, '[' + run + '] The exported log does not name the interface', 'The header of an export should also name the interface version, or a reader cannot tell which sdk formatted it.\n')
issue('sdk_issue', sdk, '[' + run + '] Tell the interface version', 'workbench-app needs a way to ask which interface version the formatter speaks.\n')
pull('draft_pull', 'sdk', run + '/draft', '[' + run + '] Draft: describe the sample', (dir) => appendFileSync(join(dir, 'README.md'), '\nThe sample in `samples/one.log` has one line.\n'), ['--draft'])
pull('review_pull', 'app', run + '/review', '[' + run + '] Refuse an empty log', (dir) =>
  writeFileSync(join(dir, 'src/export.sh'), '#!/bin/sh\nset -eu\nhere=$(cd "$(dirname "$0")/.." && pwd)\nformat=${WORKBENCH_FORMAT:-cat}\n[ -s $1 ] || exit 0\nprintf \'# workbench-app %s\\n\' "$(cat "$here/VERSION")"\n$format < "$1"\n'))
