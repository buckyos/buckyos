const calm = { GIT_TERMINAL_PROMPT: '0', GH_PROMPT_DISABLED: '1', GH_NO_UPDATE_NOTIFIER: '1', NO_COLOR: '1' }
const signed = {
  GIT_AUTHOR_NAME: '{author}',
  GIT_AUTHOR_EMAIL: '{email}',
  GIT_COMMITTER_NAME: '{author}',
  GIT_COMMITTER_EMAIL: '{email}',
}
const person = { author: 'line', email: 'line' }
const withGh = ['git', '-c', 'credential.helper=', '-c', 'credential.https://github.com.helper=!gh auth git-credential']
const remote = 'https://github.com/{repo}.git'
const managed = 'repos/{slug}.git'
const at = (slug, more = {}) => ({ slug: 'id', ...more })
const action = (argv, params = {}, more = {}) => ({ argv, ...(Object.keys(params).length ? { params } : {}), ...more })
const gh = (argv, params = {}, more = {}) => action(['gh', ...argv], params, { env: calm, max_calls: 50, ...more })
const git = (argv, params = {}, more = {}) => action(['git', ...argv], at('slug', params), { cwd: managed, max_calls: 100, ...more })
const online = (argv, params = {}, more = {}) =>
  action([...withGh, ...argv], at('slug', params), { cwd: managed, env: calm, timeout_secs: 1800, max_calls: 50, ...more })
const api = (path, jq, params, more) => gh(['api', path, ...(jq ? ['--jq', jq] : ['--silent'])], params, more)

const github = {
  gh_version: gh(['--version'], {}, { max_calls: 1, example: { exit_code: 0, stdout: 'gh version 2.90.0' } }),
  git_version: action(['git', '--version'], {}, { max_calls: 1 }),
  login: gh(['auth', 'status', '--hostname', 'github.com'], {}, { max_calls: 1, quiet: true }),
  account: api('user', '.login', {}, { max_calls: 1 }),
  repo: gh(['repo', 'view', '{repo}', '--json', 'id,nameWithOwner,defaultBranchRef,viewerPermission,hasIssuesEnabled,isArchived'], {
    repo: 'github_repo',
  }),
  branch: api('repos/{repo}/git/ref/heads/{branch}', '.object.sha', { repo: 'github_repo', branch: 'git_ref' }),
  can_issues: api('repos/{repo}/issues?per_page=1', '', { repo: 'github_repo' }),
  can_pulls: api('repos/{repo}/pulls?per_page=1', '', { repo: 'github_repo' }),
  can_actions: api('repos/{repo}/actions/runs?per_page=1', '', { repo: 'github_repo' }),
}
const issueRow =
  '.[] | {number, title, state, updated_at, html_url, author: .user.login, pull: (.pull_request != null), body: ((.body // "")[0:6000])}'
const issues = {
  issues_open: gh(['api', '--paginate', 'repos/{repo}/issues?state=open&sort=updated&direction=asc&per_page=100', '--jq', issueRow], {
    repo: 'github_repo',
  }, { timeout_secs: 900 }),
  issues_since: gh(
    ['api', '--paginate', 'repos/{repo}/issues?state=all&sort=updated&direction=asc&per_page=100&since={since}', '--jq', issueRow],
    { repo: 'github_repo', since: 'time' },
    { timeout_secs: 900 },
  ),
}
const pullFields = 'number,title,url,state,isDraft,author,baseRefName,headRefName,headRefOid,updatedAt,statusCheckRollup'
const pulls = {
  pulls: gh(['pr', 'list', '-R', '{repo}', '--state', 'open', '--limit', '500', '--json', pullFields], { repo: 'github_repo' }, { timeout_secs: 600 }),
  pull: gh(['pr', 'view', '{number}', '-R', '{repo}', '--json', pullFields], { repo: 'github_repo', number: 'integer' }, { max_calls: 200 }),
}
const base = {
  init: action(['git', 'init', '--bare', '--quiet', managed], at('slug'), { max_calls: 20 }),
  fetch_base: online(['fetch', '--quiet', '--no-tags', remote, '+refs/heads/{branch}:refs/aiws/base/{branch}'], {
    repo: 'github_repo',
    branch: 'git_ref',
  }),
  base_sha: git(['rev-parse', '--verify', '--quiet', 'refs/aiws/base/{branch}'], { branch: 'git_ref' }),
  head_sha: git(['rev-parse', '--verify', '--quiet', 'refs/heads/{branch}'], { branch: 'git_ref' }),
}
const compare = {
  has: git(['cat-file', '-e', '{sha}'], { sha: 'git_commit' }),
  ancestor: git(['merge-base', '--is-ancestor', '{old}', '{sha}'], { old: 'git_commit', sha: 'git_commit' }),
}
const send = {
  has: compare.has,
  bundle: git(['bundle', 'create', '--quiet', '{file:out}', '{ref}'], { ref: 'git_ref' }, { timeout_secs: 1800 }),
  bundle_since: git(['bundle', 'create', '--quiet', '{file:out}', '{ref}', '^{have}'], { ref: 'git_ref', have: 'git_commit' }, { timeout_secs: 1800 }),
}
const branches = {
  remote_head: online(['ls-remote', '--heads', remote, 'refs/heads/{branch}'], { repo: 'github_repo', branch: 'git_ref' }),
  open_branch: git(['update-ref', 'refs/heads/{branch}', '{sha}'], { branch: 'git_ref', sha: 'git_commit' }),
}
const deliver = {
  push: online(['push', '--quiet', remote, '{sha}:refs/heads/{branch}'], { repo: 'github_repo', branch: 'git_ref', sha: 'git_commit' }),
  issues_marked: gh(
    [
      'api',
      '--paginate',
      'repos/{repo}/issues?state=all&sort=created&direction=desc&per_page=100&since={since}',
      '--jq',
      '.[] | select(.pull_request == null and ((.body // "") | contains("aiws:delivery"))) | {number, html_url, state, body}',
    ],
    { repo: 'github_repo', since: 'time' },
  ),
  issue: api('repos/{repo}/issues/{number}', '{number, html_url, state, title, body}', { repo: 'github_repo', number: 'integer' }),
  issue_create: gh(['issue', 'create', '-R', '{repo}', '--title={title}', '--body-file', '{file:body}'], { repo: 'github_repo', title: 'line' }),
  issue_edit: gh(['issue', 'edit', '{number}', '-R', '{repo}', '--body-file', '{file:body}'], { repo: 'github_repo', number: 'integer' }),
  pulls_of: gh(
    ['pr', 'list', '-R', '{repo}', '--state', 'all', '--head', '{branch}', '--limit', '50', '--json', 'number,url,state,body,isDraft,baseRefName,headRefOid'],
    { repo: 'github_repo', branch: 'git_ref' },
  ),
  pull_create: gh(
    ['pr', 'create', '-R', '{repo}', '--base', '{base}', '--head', '{branch}', '--title={title}', '--body-file', '{file:body}'],
    { repo: 'github_repo', base: 'git_ref', branch: 'git_ref', title: 'line' },
  ),
  pull_draft: gh(
    ['pr', 'create', '-R', '{repo}', '--base', '{base}', '--head', '{branch}', '--draft', '--title={title}', '--body-file', '{file:body}'],
    { repo: 'github_repo', base: 'git_ref', branch: 'git_ref', title: 'line' },
  ),
}
const titles = {
  gh_version: '查看 gh 版本',
  git_version: '查看 git 版本',
  login: '检查 gh 登录',
  account: '读取登录账号',
  repo: '读取仓库权限',
  branch: '读取目标分支',
  can_issues: '检查 Issue 权限',
  can_pulls: '检查 PR 权限',
  can_actions: '检查 Actions 权限',
  issues_open: '读取打开的 Issue',
  issues_since: '读取有变化的 Issue',
  pulls: '读取打开的 PR',
  pull: '读取 PR',
  codex: '运行 Codex',
  claude: '运行 Claude Code',
  init: '准备本地仓库',
  fetch_base: '拉取目标分支',
  base_sha: '读取目标分支提交',
  head_sha: '读取开发分支提交',
  tree: '列出仓库文件',
  readme: '读取 README',
  remote_head: '查看远程分支',
  open_branch: '建立开发分支',
  ancestor: '核对提交的先后关系',
  has: '查看已有提交',
  bundle: '打包全部提交',
  bundle_since: '打包新增提交',
  receive: '收下提交包',
  got: '读取收到的提交',
  advance: '更新开发分支',
  stat: '统计改动',
  seen: '查看设备上的提交',
  take: '导入提交包',
  mark: '标记提交',
  trees: '查看已有工作目录',
  open: '打开工作目录',
  status: '查看未提交的改动',
  head: '读取当前提交',
  on: '查看当前分支',
  forward: '更新到最新提交',
  add: '暂存改动',
  commit: '提交改动',
  has_check: '查找验证脚本',
  check: '运行仓库验证',
  give: '打包交回的提交',
  claim: '领取测试环境',
  release: '归还测试环境',
  merge: '合并开发分支',
  conflicts: '列出冲突文件',
  has_joint: '查找联合验证脚本',
  joint: '运行联合验证',
  close: '清理工作目录',
  push: '推送开发分支',
  issues_marked: '按标识查找主 Issue',
  issue: '读取主 Issue',
  issue_create: '创建主 Issue',
  issue_edit: '更新主 Issue 的 PR 清单',
  pulls_of: '查找分支已有的 PR',
  pull_create: '创建 PR',
  pull_draft: '创建草稿 PR',
  diff: '读取改动',
  pull_checks: '读取 PR 检查',
  fetch_pull: '拉取 PR 提交',
  reviews: '读取已有审查',
  comment: '发送评论',
  request: '请求修改',
  build: '读取 CI 结论',
  download: '下载 CI 产物',
  sums: '核对校验和',
  listed: '列出产物',
  version: '读取产物版本',
  attest: '核对签名',
  pack: '打包产物',
  space: '准备测试目录',
  unpack: '解开产物',
  try: '检查依赖，运行安装、升级或回归',
}
const pick = (from, names) => Object.fromEntries(names.map((name) => [name, from[name]]))
const target = (title, actions, files = [], os) => ({
  title,
  ...(os ? { os } : {}),
  ...(files.length ? { files: Object.fromEntries(files.map(([name, path]) => [name, 'runs/{run_id}/' + path])) } : {}),
  actions: Object.fromEntries(Object.entries(actions).map(([name, one]) => [name, { title: titles[name], ...one }])),
})
const ood = (actions, files) => target('OOD1（GitHub）', actions, files, ['linux'])

const ask = {
  codex: (sandbox, cwd) =>
    action(
      ['codex', 'exec', '--sandbox', sandbox, '--skip-git-repo-check', '--output-last-message', '{file:answer}', '-'],
      cwd.includes('{todo}') ? { todo: 'id' } : {},
      { cwd, stdin: 'prompt', timeout_secs: 3600 },
    ),
  claude: (tools, cwd) =>
    action(
      ['claude', '-p', '--output-format', 'json', ...(tools.includes('Edit') ? ['--permission-mode', 'acceptEdits'] : []), '--allowedTools', tools],
      cwd.includes('{todo}') ? { todo: 'id' } : {},
      { cwd, stdin: 'prompt', timeout_secs: 3600 },
    ),
}
const readers = (cwd) => ({ codex: ask.codex('read-only', cwd), claude: ask.claude('Read,Glob,Grep', cwd) })
const talk = [
  ['prompt', 'prompt.md'],
  ['answer', 'answer.txt'],
]
const take = {
  init: base.init,
  has: compare.has,
  seen: git(['rev-parse', '--verify', '--quiet', 'refs/aiws/seen']),
  take: git(['fetch', '--quiet', '--no-tags', '{file:in}', '+{ref}:refs/aiws/in/{branch}'], { ref: 'git_ref', branch: 'git_ref' }, { timeout_secs: 1800 }),
  mark: git(['update-ref', 'refs/aiws/seen', '{sha}'], { sha: 'git_commit' }),
}
const inTree = (argv, params = {}, more = {}) => action(['git', ...argv], { todo: 'id', ...params }, { cwd: 'work/{todo}', max_calls: 3, ...more })
const script = (name) => ['-c', 'alias.aiws-check=!sh .aiws/' + name + '.sh', 'aiws-check']
const desk = {
  ...take,
  trees: git(['worktree', 'list', '--porcelain']),
  open: git(['worktree', 'add', '--quiet', '--force', '-B', '{branch}', '../../work/{todo}', '{sha}'], {
    branch: 'git_ref',
    todo: 'id',
    sha: 'git_commit',
  }, { timeout_secs: 900 }),
  status: inTree(['status', '--porcelain']),
  head: inTree(['rev-parse', 'HEAD']),
  on: inTree(['symbolic-ref', '--short', 'HEAD']),
  forward: inTree(['merge', '--ff-only', '--quiet', '{sha}'], { sha: 'git_commit' }),
  codex: ask.codex('workspace-write', 'work/{todo}'),
  claude: ask.claude('Read,Edit,Write,Glob,Grep,Bash', 'work/{todo}'),
  add: inTree(['add', '--all']),
  commit: inTree(['-c', 'commit.gpgsign=false', 'commit', '--quiet', '--file', '{file:message}'], person, { env: signed }),
  has_check: inTree(['cat-file', '-e', 'HEAD:.aiws/verify.sh']),
  check: inTree(script('verify'), {}, { timeout_secs: 3600 }),
  give: git(['bundle', 'create', '--quiet', '{file:out}', 'refs/heads/{branch}', '^{old}'], { branch: 'git_ref', old: 'git_commit' }, { timeout_secs: 1800 }),
}
const receive = {
  receive: git(['fetch', '--quiet', '--no-tags', '{file:in}', '+refs/heads/{branch}:refs/aiws/got/{run_id}'], { branch: 'git_ref' }, { timeout_secs: 1800 }),
  got: git(['rev-parse', '--verify', '--quiet', 'refs/aiws/got/{run_id}']),
  advance: git(['update-ref', 'refs/heads/{branch}', '{sha}', '{old}'], { branch: 'git_ref', sha: 'git_commit', old: 'git_commit' }),
  stat: git(['diff', '--stat=120', '{old}', '{sha}'], { old: 'git_commit', sha: 'git_commit' }),
}
const room = (argv, params = {}, more = {}) => action(['git', ...argv], { name: 'id', ...params }, { cwd: 'dv/{run_id}/{name}', max_calls: 60, ...more })
const hook = (name) =>
  action(
    ['git', '-c', 'alias.aiws-hook=!IFS=; cd ${GIT_PREFIX:-.}; if [ -f hooks/' + name + '.sh ]; then exec sh hooks/' + name + '.sh; fi', 'aiws-hook'],
    {},
    { timeout_secs: 1800 },
  )
const lab = {
  ...take,
  claim: hook('claim'),
  release: hook('release'),
  open: git(['worktree', 'add', '--quiet', '--force', '--detach', '../../dv/{run_id}/{name}', '{sha}'], { name: 'id', sha: 'git_commit' }, { timeout_secs: 900 }),
  merge: room(['-c', 'commit.gpgsign=false', 'merge', '--no-ff', '--no-edit', '--quiet', '{sha}'], { sha: 'git_commit', ...person }, { env: signed }),
  conflicts: room(['diff', '--name-only', '--diff-filter=U']),
  head: room(['rev-parse', 'HEAD']),
  has_check: room(['cat-file', '-e', 'HEAD:.aiws/verify.sh']),
  check: room(script('verify'), {}, { timeout_secs: 3600 }),
  has_joint: room(['cat-file', '-e', 'HEAD:.aiws/integration.sh']),
  joint: room(script('integration'), {}, { timeout_secs: 3600 }),
  close: git(['worktree', 'remove', '--force', '../../dv/{run_id}/{name}'], { name: 'id' }),
}
const candidate = {
  build: gh(['run', 'view', '{build}', '-R', '{repo}', '--json', 'headSha,headBranch,status,conclusion,workflowName,url'], {
    repo: 'github_repo',
    build: 'integer',
  }),
  download: gh(
    ['run', 'download', '{build}', '-R', '{repo}', '--name={artifact}', '--dir', 'runs/{run_id}/candidate'],
    { repo: 'github_repo', build: 'integer', artifact: 'line' },
    { timeout_secs: 1800 },
  ),
  sums: action(['sha256sum', '--check', '--strict', 'SHA256SUMS'], {}, { cwd: 'runs/{run_id}/candidate' }),
  listed: action(['cat', 'SHA256SUMS'], {}, { cwd: 'runs/{run_id}/candidate' }),
  version: action(['cat', 'VERSION'], {}, { cwd: 'runs/{run_id}/candidate' }),
  attest: gh(['attestation', 'verify', 'runs/{run_id}/candidate/{name}', '-R', '{repo}'], { repo: 'github_repo', name: 'id' }),
  pack: action(['tar', '-cf', '{file:out}', '-C', 'runs/{run_id}/candidate', '.'], {}, { timeout_secs: 900 }),
}
const box = {
  claim: hook('claim'),
  release: hook('release'),
  space: action(['git', 'init', '--quiet', 'runs/{run_id}/candidate']),
  unpack: action(['tar', '-xf', '{file:in}', '-C', 'runs/{run_id}/candidate'], {}, { timeout_secs: 900 }),
  try: action(['git', '-c', 'alias.aiws-check=!sh ./release-test.sh', 'aiws-check', '{part}'], { part: { type: 'enum', values: ['depends', 'install', 'upgrade', 'regress'] } }, {
    cwd: 'runs/{run_id}/candidate',
    timeout_secs: 3600,
    max_calls: 4,
  }),
}

export const targets = {
  status: { github: ood(github) },
  sync: { github: ood({ ...pick(github, ['login', 'repo']), ...issues }) },
  scan: { github: ood({ ...pick(github, ['login', 'repo']), ...pulls }) },
  read: { dev: target('开发机（只读）', readers('runs/{run_id}'), talk) },
  split: {
    github: ood({ ...base, tree: git(['ls-tree', '-r', '--name-only', '{sha}'], { sha: 'git_commit' }), readme: git(['show', '{sha}:README.md'], { sha: 'git_commit' }) }),
    dev: target('开发机（只读）', readers('runs/{run_id}'), talk),
  },
  start: { github: ood({ ...pick(github, ['login']), ...base, ...branches, ancestor: compare.ancestor }) },
  step: {
    github: ood({ ...pick(base, ['init', 'head_sha']), ...send, ...receive, ancestor: compare.ancestor }, [['out', 'to-device.bundle'], ['in', 'from-device.bundle']]),
    dev: target('开发机', desk, [...talk, ['message', 'message.txt'], ['in', 'in.bundle'], ['out', 'out.bundle']]),
  },
  verify: {
    github: ood({ ...pick(base, ['base_sha', 'head_sha']), ...send, ancestor: compare.ancestor }, [['out', 'to-device.bundle']]),
    dv: target('DV 环境', lab, [['in', 'in.bundle']], ['linux', 'macos']),
  },
  deliver: { github: ood({ ...pick(github, ['login', 'account', 'repo']), ...base, ...compare, remote_head: branches.remote_head, ...deliver }, [['body', 'body.md']]) },
  audit: {
    github: ood(
      {
        ...pick(github, ['login']),
        pull: gh(['pr', 'view', '{number}', '-R', '{repo}', '--json', pullFields + ',body,files,reviewDecision'], { repo: 'github_repo', number: 'integer' }),
        diff: gh(['pr', 'diff', '{number}', '-R', '{repo}', '--color', 'never'], { repo: 'github_repo', number: 'integer' }),
        pull_checks: gh(['pr', 'checks', '{number}', '-R', '{repo}'], { repo: 'github_repo', number: 'integer' }),
        init: base.init,
        fetch_pull: online(['fetch', '--quiet', '--no-tags', remote, '+refs/pull/{number}/head:refs/aiws/pull/{number}'], { repo: 'github_repo', number: 'integer' }),
        ...send,
      },
      [['out', 'to-device.bundle']],
    ),
    dev: target(
      '开发机（只读）',
      {
        ...take,
        open: git(['worktree', 'add', '--quiet', '--force', '--detach', '../../review/{run_id}', '{sha}'], { sha: 'git_commit' }, { timeout_secs: 900 }),
        close: git(['worktree', 'remove', '--force', '../../review/{run_id}']),
        ...readers('review/{run_id}'),
      },
      [...talk, ['in', 'in.bundle']],
    ),
  },
  back: {
    github: ood(
      {
        login: github.login,
        pull: pulls.pull,
        reviews: gh(
          ['api', '--paginate', 'repos/{repo}/pulls/{number}/reviews?per_page=100', '--jq', '.[] | select((.body // "") | contains("aiws:review")) | {html_url, body}'],
          { repo: 'github_repo', number: 'integer' },
        ),
        comment: gh(['pr', 'review', '{number}', '-R', '{repo}', '--comment', '--body-file', '{file:body}'], { repo: 'github_repo', number: 'integer' }),
        request: gh(['pr', 'review', '{number}', '-R', '{repo}', '--request-changes', '--body-file', '{file:body}'], { repo: 'github_repo', number: 'integer' }),
      },
      [['body', 'body.md']],
    ),
  },
  test: { github: ood({ login: github.login, ...candidate }, [['out', 'candidate.tar']]), box: target('发布测试环境', box, [['in', 'candidate.tar']]) },
}
