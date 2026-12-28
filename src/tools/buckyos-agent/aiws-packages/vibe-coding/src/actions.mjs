const github = (name, max_calls = 1) => ({ id: 'github.' + name, resource: 'github', version: 1, max_calls })
const coding = (name, resource = 'dev') => ({ id: 'coding.' + name, resource, version: 1, max_calls: 1 })

export const commands = {
  status: [github('status', 50)],
  sync: [github('issues', 100)],
  scan: [github('pulls', 50), github('pull', 100)],
  read: [coding('analyze')],
  split: [github('snapshot', 50), coding('analyze')],
  start: [github('prepare', 40)],
  step: [github('bundle'), coding('develop'), github('accept')],
  verify: [github('bundle', 40), coding('verify', 'dv')],
  deliver: [github('status', 41), github('push', 40), github('issue', 2), github('propose', 40)],
  audit: [github('pull'), coding('analyze')],
  back: [github('pull'), github('review')],
  test: [github('candidate'), coding('test', 'box')],
}
