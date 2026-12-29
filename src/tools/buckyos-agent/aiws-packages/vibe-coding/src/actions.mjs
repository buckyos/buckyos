const github = (name, max_calls = 1) => ({ id: 'github.' + name, resource: 'github', version: 1, max_calls })
const coding = (name, resource = 'dev') => ({ id: 'coding.' + name, resource, version: 1, max_calls: 1 })

export const commands = {
  status: [github('status', 50)],
  sync: [github('issues', 100)],
  scan: [github('pulls', 50), github('pull', 100)],
  project: [github('bundle', 40), coding('project')],
  lifecycle: [github('bundle', 40), coding('project')],
  read: [coding('project'), coding('analyze')],
  split: [coding('project'), github('bundle', 40), coding('worktree')],
  start: [github('bundle', 40), { ...coding('project'), max_calls: 40 }, github('prepare', 80)],
  step: [github('bundle', 40), coding('worktree'), coding('develop'), coding('project'), github('accept', 40)],
  verify: [github('bundle', 40), coding('verify', 'dv')],
  deliver: [github('status', 41), github('push', 40), github('issue', 2), github('propose', 40)],
  audit: [github('pull'), coding('analyze')],
  back: [github('pull'), github('review')],
  test: [github('candidate'), coding('test', 'box')],
}
