import { lstatSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { GitHub, load, options, repoPath, runId } from './env.mjs'

const { config: path, run, write, rest } = options()
if (rest.length) throw Error('project-fixture.mjs --config FILE --run RUN [--write]')
const config = load(path)
const { repos } = config.github
const app = repoPath(config, 'app')
const sdk = repoPath(config, 'sdk')
const branch = 'version/' + runId(run)
if (repos.app.name !== 'workbench-app' || repos.sdk.name !== 'workbench-sdk' || repos.app.base === branch) {
  throw Error('Use the original workbench-app and workbench-sdk test branches.')
}
for (const { base } of Object.values(repos)) {
  if (!/^[A-Za-z0-9_][A-Za-z0-9_/-]{0,127}$/.test(base) || base.includes('//') || base.endsWith('/')) throw Error('Invalid fixture base')
}
const layout = [
  { name: 'app', repo: app, base: branch, role: 'write' },
  { name: 'sdk', repo: sdk, base: repos.sdk.base, role: 'read' },
]
const source = (name) => readFileSync(new URL('./project-fixture/' + name, import.meta.url), 'utf8')
const files = [
  ['AGENTS.md', source('AGENTS.md'), '100644'],
  ['.aiws/prepare', source('prepare'), '100755'],
  ['.aiws/project.json', JSON.stringify(layout, null, 2) + '\n', '100644'],
]

console.log(JSON.stringify({ from: repos.app.base, layout, files: files.map(([name]) => name) }, null, 2))
if (!write) {
  console.log('Preview only. Add --write to publish this new test version branch.')
  process.exit(0)
}

const gh = new GitHub(config)
const url = (repo) => 'https://github.com/' + repo + '.git'
const dir = mkdtempSync(join(tmpdir(), 'aiws-product-'))
const git = (...args) => gh.git(dir, ['-c', 'core.hooksPath=/dev/null', ...args])
try {
  git('ls-remote', '--exit-code', '--heads', url(sdk), 'refs/heads/' + repos.sdk.base)
  git('clone', '--quiet', '--branch', repos.app.base, url(app), '.')
  const existing = git('branch', '--remotes', '--list', 'origin/' + branch)
  if (existing) {
    for (const [name, text, mode] of files) {
      if (!git('ls-tree', 'origin/' + branch, '--', name).startsWith(mode + ' blob ') ||
          git('show', 'origin/' + branch + ':' + name) !== text.trim()) {
        throw Error('The test branch is already in use. Check its files or choose a fresh run.')
      }
    }
    console.log('Reusing ' + app + ' ' + branch + ' ' + git('rev-parse', 'origin/' + branch))
  } else {
    if (!lstatSync(join(dir, '.aiws')).isDirectory() || !lstatSync(join(dir, 'src/export.sh')).isFile()) {
      throw Error('Run the original test setup first.')
    }
    git('switch', '--quiet', '--create', branch)
    for (const [name, text, mode] of files) {
      writeFileSync(join(dir, name), text, { flag: 'wx', mode: mode === '100755' ? 0o755 : 0o644 })
    }
    git('add', '--', ...files.map(([name]) => name))
    git('update-index', '--chmod=+x', '.aiws/prepare')
    git('-c', 'user.name=AIWS acceptance', '-c', 'user.email=acceptance@example.invalid', 'commit', '--quiet', '-m', 'Provide the AIWS project entry')
    gh.push(app, dir, branch)
    console.log('Prepared ' + app + ' ' + branch + ' ' + git('rev-parse', 'HEAD'))
  }
} finally {
  rmSync(dir, { recursive: true, force: true })
}
